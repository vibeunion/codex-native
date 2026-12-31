use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveMention<'a> {
    Skill { token_start: usize, query: &'a str },
    File { token_start: usize, query: &'a str },
}

/// Extracts an active `$skill` or `@file` mention from the trailing whitespace-delimited token.
pub(crate) fn extract_active_mention(input: &str) -> Option<ActiveMention<'_>> {
    if super::slash_commands::extract_active_slash_query(input).is_some() {
        return None;
    }

    let token_start = input
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map(|(idx, ch)| idx + ch.len_utf8())
        .unwrap_or(0);

    let token = &input[token_start..];
    if let Some(query) = token.strip_prefix('$') {
        return Some(ActiveMention::Skill { token_start, query });
    }
    if let Some(query) = token.strip_prefix('@') {
        return Some(ActiveMention::File { token_start, query });
    }
    None
}

/// Strips the active mention token beginning at `token_start`, keeping clean spacing
/// before any preceding text.
pub(crate) fn strip_active_mention(input: &str, token_start: usize) -> String {
    let prefix = input.get(..token_start).unwrap_or("");
    if token_start == 0 {
        return String::new();
    }
    let trimmed = prefix.trim_end();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed} ")
    }
}

pub(crate) fn score_fuzzy_match_lower(text: &str, query_lower: &str) -> Option<usize> {
    if query_lower.is_empty() {
        return Some(0);
    }
    if text.is_ascii() && query_lower.is_ascii() {
        let tb = text.as_bytes();
        let qb = query_lower.as_bytes();
        if tb.len() >= qb.len() && tb[..qb.len()].eq_ignore_ascii_case(qb) {
            return Some(tb.len() - qb.len());
        }
        if let Some(idx) = tb
            .windows(qb.len())
            .position(|w| w.eq_ignore_ascii_case(qb))
        {
            return Some(100 + idx);
        }
        let mut score = 200usize;
        let mut search_from = 0usize;
        for &qbyte in qb {
            let found = tb[search_from..]
                .iter()
                .position(|&b| b.to_ascii_lowercase() == qbyte)?;
            score += found;
            search_from += found + 1;
        }
        return Some(score + tb.len().saturating_sub(qb.len()));
    }
    let text_lower = text.to_lowercase();
    if text_lower.starts_with(query_lower) {
        return Some(text_lower.len() - query_lower.len());
    }
    if let Some(idx) = text_lower.find(query_lower) {
        return Some(100 + idx);
    }
    let mut score = 200usize;
    let mut search_from = 0usize;
    for ch in query_lower.chars() {
        let found = text_lower[search_from..].find(ch)?;
        score += found;
        search_from += found + ch.len_utf8();
    }
    Some(score + text_lower.len().saturating_sub(query_lower.len()))
}

pub(crate) fn filter_skills<'a>(
    skills: &'a [cnx_runtime::Skill],
    query: &str,
) -> Vec<&'a cnx_runtime::Skill> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return skills.iter().take(8).collect();
    }
    let mut scored: Vec<(usize, &'a cnx_runtime::Skill)> = skills
        .iter()
        .filter_map(|skill| {
            let best = [
                (skill.id.as_str(), 0usize),
                (skill.name.as_str(), 10usize),
                (skill.name_en.as_str(), 10usize),
                (skill.description.as_str(), 80usize),
                (skill.description_en.as_str(), 80usize),
            ]
            .into_iter()
            .filter_map(|(candidate, weight)| {
                score_fuzzy_match_lower(candidate, &normalized).map(|s| s + weight)
            })
            .min()?;
            Some((best, skill))
        })
        .collect();
    scored.sort_by(|(a_score, a), (b_score, b)| {
        a_score
            .cmp(b_score)
            .then_with(|| a.id.len().cmp(&b.id.len()))
            .then_with(|| a.id.cmp(&b.id))
    });
    scored.into_iter().take(8).map(|(_, skill)| skill).collect()
}

pub(crate) fn collect_workspace_files(workspace_dir: &Path, max_files: usize) -> Vec<String> {
    let ignore = cnx_runtime::workspace_context::load_ignore_rules(workspace_dir);
    let mut files = Vec::new();
    let mut stack: Vec<PathBuf> = vec![workspace_dir.to_path_buf()];

    while let Some(dir) = stack.pop() {
        if files.len() >= max_files {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<(PathBuf, std::fs::FileType)> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let ft = entry.file_type().ok()?;
                Some((entry.path(), ft))
            })
            .collect();
        children.sort_by(|a, b| a.0.cmp(&b.0));
        for (path, ft) in children.into_iter().rev() {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') || matches!(name, "target" | "node_modules" | "dist") {
                continue;
            }
            if ft.is_symlink() {
                continue;
            }
            let rel = path.strip_prefix(workspace_dir).unwrap_or(&path);
            let is_dir = ft.is_dir();
            if ignore.is_ignored(rel, is_dir) {
                continue;
            }
            if is_dir {
                stack.push(path);
            } else if ft.is_file() {
                files.push(rel.to_string_lossy().replace('\\', "/"));
                if files.len() >= max_files {
                    break;
                }
            }
        }
    }

    files.sort();
    files
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualMentionSpec {
    pub token: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
}

pub const VIRTUAL_MENTIONS: &[VirtualMentionSpec] = &[
    VirtualMentionSpec {
        token: "@diff",
        label_zh: "@diff (当前工作区 Git 变更)",
        label_en: "@diff (Current workspace diff)",
        desc_zh: "注入当前未提交与已暂存的 Git diff 摘要",
        desc_en: "Inject current unstaged + staged git diff",
    },
    VirtualMentionSpec {
        token: "@staged",
        label_zh: "@staged (仅已暂存 Git Diff)",
        label_en: "@staged (Staged git diff only)",
        desc_zh: "仅注入已暂存（git diff --cached）的准备提交变更",
        desc_en: "Inject only staged changes ready for commit (git diff --cached)",
    },
    VirtualMentionSpec {
        token: "@branch",
        label_zh: "@branch (当前分支提交与状态)",
        label_en: "@branch (Branch commits & sync)",
        desc_zh: "注入当前分支名、upstream 同步状态与近期提交清单",
        desc_en: "Inject active branch name, upstream status, and recent branch commits",
    },
    VirtualMentionSpec {
        token: "@clipboard",
        label_zh: "@clipboard (剪贴板内容·已脱敏)",
        label_en: "@clipboard (Clipboard text, redacted)",
        desc_zh: "读取系统剪贴板文本并自动经 DLP 脱敏后注入上下文",
        desc_en: "Inject system clipboard text after DLP secret redaction",
    },
    VirtualMentionSpec {
        token: "@commit",
        label_zh: "@commit (最近提交记录)",
        label_en: "@commit (Recent commits)",
        desc_zh: "注入最近 8 条提交与 HEAD 变更详情",
        desc_en: "Inject recent commit history and HEAD patch summary",
    },
    VirtualMentionSpec {
        token: "@commit:",
        label_zh: "@commit:<ref> (指定提交详情)",
        label_en: "@commit:<ref> (Specific commit patch)",
        desc_zh: "注入指定 commit hash 或 ref 的 diff 与变更统计（如 @commit:HEAD~1）",
        desc_en: "Inject diff & stats for a specific commit ref (e.g. @commit:HEAD~1)",
    },
    VirtualMentionSpec {
        token: "@pr",
        label_zh: "@pr (当前 GitHub PR 上下文)",
        label_en: "@pr (Open GitHub PR context)",
        desc_zh: "注入当前分支 PR 标题、状态与评审意见",
        desc_en: "Inject open PR title, checks, and review comments",
    },
    VirtualMentionSpec {
        token: "@pr:",
        label_zh: "@pr:<num> (指定 PR Diff 与评论)",
        label_en: "@pr:<num> (Specific PR diff & comments)",
        desc_zh: "注入指定编号 Pull Request 的详情、评论与 diff（如 @pr:42）",
        desc_en: "Inject details, comments, and diff for a specific PR (e.g. @pr:42)",
    },
    VirtualMentionSpec {
        token: "@issue",
        label_zh: "@issue (仓库开放 Issue 列表)",
        label_en: "@issue (Open GitHub issues)",
        desc_zh: "注入近期 Open Issues 列表作为参考",
        desc_en: "Inject recent open issues summary",
    },
    VirtualMentionSpec {
        token: "@issue:",
        label_zh: "@issue:<num> (指定 Issue 详情)",
        label_en: "@issue:<num> (Specific Issue details)",
        desc_zh: "注入指定编号 Issue 的正文、标签与讨论评论（如 @issue:18）",
        desc_en: "Inject body, labels, and comments for a specific Issue (e.g. @issue:18)",
    },
    VirtualMentionSpec {
        token: "@terminal",
        label_zh: "@terminal (活跃终端最近输出)",
        label_en: "@terminal (Recent PTY output)",
        desc_zh: "注入当前交互终端最近 80 行输出与报错",
        desc_en: "Inject tail 80 lines of the active PTY terminal",
    },
    VirtualMentionSpec {
        token: "@docs",
        label_zh: "@docs (本地参考资料库与 Repo Wiki)",
        label_en: "@docs (Local Reference Docs & Repo Wiki)",
        desc_zh: "检索本地缓存的技术文档、PDF/Office 规范、沉淀产物与 Repo Wiki（也支持 @doc:<slug>）",
        desc_en: "Search indexed web/llms.txt docs, PDF/Office specs, saved artifacts & Repo Wiki (@doc:<slug>)",
    },
    VirtualMentionSpec {
        token: "@problems",
        label_zh: "@problems (LSP 编译诊断列表)",
        label_en: "@problems (Cached LSP diagnostics)",
        desc_zh: "注入当前工作区已缓存的 LSP 错误与警告诊断列表",
        desc_en: "Inject cached LSP error/warning diagnostics for the workspace",
    },
    VirtualMentionSpec {
        token: "@folder:",
        label_zh: "@folder:<path> (工作区目录清单)",
        label_en: "@folder:<path> (Workspace directory listing)",
        desc_zh: "按工作区相对目录安全枚举文件树与大小（例如 @folder:src）",
        desc_en: "Safely enumerate a workspace subdirectory tree and file sizes (e.g. @folder:src)",
    },
    VirtualMentionSpec {
        token: "@url:",
        label_zh: "@url:<https://...> (抓取网页正文)",
        label_en: "@url:<https://...> (Fetch clean web page text)",
        desc_zh: "通过本地代理抓取并清洗指定 HTTP(S) 网页正文作为上下文",
        desc_en: "Fetch and clean an HTTP(S) web page into context (e.g. @url:https://...)",
    },
    VirtualMentionSpec {
        token: "@mcp:",
        label_zh: "@mcp:<server>:<uri> (引用 MCP 资源)",
        label_en: "@mcp:<server>:<uri> (Attach MCP resource)",
        desc_zh: "读取已连接 MCP 服务器暴露的 Resource 正文注入对话上下文",
        desc_en: "Attach resource contents from a connected MCP server",
    },
    VirtualMentionSpec {
        token: "@browser",
        label_zh: "@Browser (联动内置 GPUI 浏览器与 CDP 诊断)",
        label_en: "@Browser (Route to built-in GPUI Browser & CDP)",
        desc_zh: "自动打开或联动内置浏览器，注入当前页面 URL、控制台错误与失败请求",
        desc_en:
            "Open or link built-in GPUI browser and inject active URL, console & network errors",
    },
    VirtualMentionSpec {
        token: "@chrome",
        label_zh: "@Chrome (桥接本机已登录 Chrome / Edge 调试会话)",
        label_en: "@Chrome (Attach signed-in Chrome / Edge CDP session)",
        desc_zh: "自动探测或附着本机 Chrome 远程调试端口，直接复用已登录 Cookie 与活跃标签页",
        desc_en: "Probe or attach local Chrome/Edge remote debugging port with signed-in tabs",
    },
    VirtualMentionSpec {
        token: "@computer",
        label_zh: "@Computer (启用后台桌面应用操控)",
        label_en: "@Computer (Enable background Computer Use)",
        desc_zh: "为本轮启用原生桌面控件树与 macOS 后台免抢占焦点操控模式",
        desc_en:
            "Enable native UI tree & macOS background focus-preserving Computer Use for this turn",
    },
    VirtualMentionSpec {
        token: "@app:",
        label_zh: "@app:<Name> (定向后台操控指定应用)",
        label_en: "@app:<Name> (Target specific app in background)",
        desc_zh: "定向操控指定桌面应用窗口（如 @Figma、@Notes、@app:Simulator）而不移动物理光标",
        desc_en:
            "Target a specific desktop app in background mode (e.g. @Figma, @Notes, @app:Simulator)",
    },
];

const POPULAR_APP_SHORTHANDS: &[(&str, &str, &str, &str)] = &[
    (
        "@Simulator",
        "Simulator",
        "iOS / watchOS Simulator (后台操控)",
        "iOS Simulator (background control)",
    ),
    (
        "@Safari",
        "Safari",
        "Safari 浏览器窗口 (后台操控)",
        "Safari window (background control)",
    ),
    (
        "@Figma",
        "Figma",
        "Figma 设计稿窗口 (后台操控)",
        "Figma window (background control)",
    ),
    (
        "@Notes",
        "Notes",
        "macOS 备忘录 Notes (后台操控)",
        "macOS Notes (background control)",
    ),
    (
        "@Xcode",
        "Xcode",
        "Xcode 窗口 (后台操控)",
        "Xcode window (background control)",
    ),
    (
        "@Terminal",
        "Terminal",
        "终端窗口 TUI 操控 (后台操控)",
        "Terminal TUI window (background control)",
    ),
    (
        "@iTerm2",
        "iTerm2",
        "iTerm2 终端窗口 (后台操控)",
        "iTerm2 window (background control)",
    ),
    (
        "@WeChat",
        "WeChat",
        "微信桌面端窗口 (后台操控)",
        "WeChat desktop window (background control)",
    ),
    (
        "@Slack",
        "Slack",
        "Slack 桌面窗口 (后台操控)",
        "Slack window (background control)",
    ),
];

pub(crate) fn filter_virtual_mentions(query: &str) -> Vec<&'static VirtualMentionSpec> {
    let q = query.trim().trim_start_matches('@').to_lowercase();
    if q.is_empty() {
        return VIRTUAL_MENTIONS.iter().collect();
    }
    VIRTUAL_MENTIONS
        .iter()
        .filter(|spec| {
            let name = spec.token.trim_start_matches('@').to_lowercase();
            name.contains(&q)
        })
        .collect()
}

fn is_mention_prev_boundary_ok(prompt: &str, at_idx: usize) -> bool {
    if at_idx == 0 {
        return true;
    }
    prompt[..at_idx]
        .chars()
        .next_back()
        .is_none_or(|prev| !prev.is_ascii_alphanumeric() && !matches!(prev, '_' | '-' | '.'))
}

fn is_mention_next_boundary_ok(after: &str) -> bool {
    after
        .chars()
        .next()
        .is_none_or(|next| !next.is_ascii_alphanumeric() && !matches!(next, '_' | '-' | '/' | ':'))
}

/// Matches an `@token` virtual mention even when adjacent to non-ASCII letters or punctuation
/// (e.g. `@Browser` or `@Computer` without ASCII spaces around CJK text), while rejecting emails
/// (`"dev@browser.com"`) and longer ASCII identifiers (`"@browser_ext"`).
pub(crate) fn contains_virtual_mention_token(prompt: &str, token: &str) -> bool {
    let bare = token.trim().trim_start_matches('@');
    if bare.is_empty() {
        return false;
    }
    for (at_idx, _) in prompt.match_indices('@') {
        if !is_mention_prev_boundary_ok(prompt, at_idx) {
            continue;
        }
        let rest = &prompt[at_idx + 1..];
        if rest.len() < bare.len() || !rest.is_char_boundary(bare.len()) {
            continue;
        }
        if rest[..bare.len()].eq_ignore_ascii_case(bare)
            && is_mention_next_boundary_ok(&rest[bare.len()..])
        {
            return true;
        }
    }
    false
}

pub(crate) fn extract_virtual_mentions_from_prompt(prompt: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    for spec in VIRTUAL_MENTIONS {
        if spec.token.ends_with(':') {
            continue;
        }
        if contains_virtual_mention_token(prompt, spec.token) {
            found.push(spec.token);
        }
    }
    found
}

pub(crate) fn extract_targeted_desktop_apps(prompt: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (at_idx, _) in prompt.match_indices('@') {
        if !is_mention_prev_boundary_ok(prompt, at_idx) {
            continue;
        }
        let rest = &prompt[at_idx + 1..];
        let resolved = if rest.len() >= 4
            && rest.is_char_boundary(4)
            && rest[..4].eq_ignore_ascii_case("app:")
        {
            let raw_name: String = rest[4..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(*c, '_' | '-' | '.'))
                .collect();
            let trimmed = raw_name.trim_end_matches('.');
            (!trimmed.is_empty() && !trimmed.starts_with('-')).then(|| trimmed.replace('_', " "))
        } else {
            POPULAR_APP_SHORTHANDS
                .iter()
                .find_map(|(tok, app_name, _, _)| {
                    let bare = tok.trim_start_matches('@');
                    if rest.len() >= bare.len()
                        && rest.is_char_boundary(bare.len())
                        && rest[..bare.len()].eq_ignore_ascii_case(bare)
                        && is_mention_next_boundary_ok(&rest[bare.len()..])
                    {
                        Some((*app_name).to_string())
                    } else {
                        None
                    }
                })
        };
        if let Some(app) = resolved {
            if !out.iter().any(|e: &String| e.eq_ignore_ascii_case(&app)) {
                out.push(app);
                if out.len() >= 4 {
                    break;
                }
            }
        }
    }
    out
}

pub(crate) fn prompt_requests_chrome_bridge(prompt: &str) -> bool {
    contains_virtual_mention_token(prompt, "@chrome")
}

pub(crate) fn prompt_requests_browser_focus(prompt: &str) -> bool {
    prompt_requests_chrome_bridge(prompt) || contains_virtual_mention_token(prompt, "@browser")
}

pub(crate) fn prompt_requests_computer_use(prompt: &str) -> bool {
    !extract_targeted_desktop_apps(prompt).is_empty()
        || contains_virtual_mention_token(prompt, "@computer")
        || contains_virtual_mention_token(prompt, "@desktop")
        || contains_virtual_mention_token(prompt, "@cua")
}

/// Detects natural-language requests for native CDP browser automation or OS desktop automation
/// so `CodexCompatible` turns route to built-in `PiAgent` (`BrowserTool` / `DesktopTool`) rather
/// than an external `codex app-server` subprocess that lacks native GUI tools.
#[cfg_attr(not(feature = "codex-harness"), allow(dead_code))]
pub(crate) fn prompt_requests_native_gui_automation(prompt: &str) -> bool {
    if prompt_requests_browser_focus(prompt) || prompt_requests_computer_use(prompt) {
        return true;
    }
    const ZH_PATTERNS: &[&str] = &[
        "控制浏览器",
        "操控浏览器",
        "操作浏览器",
        "浏览器控制",
        "浏览器自动化",
        "打开浏览器",
        "启动浏览器",
        "浏览器截图",
        "网页截图",
        "浏览器快照",
        "控制桌面",
        "操控桌面",
        "操作桌面",
        "控制电脑",
        "操控电脑",
        "后台操控",
        "桌面控制",
        "桌面自动化",
        "截取屏幕",
        "截个屏",
        "桌面截屏",
        "桌面截图",
        "屏幕截图",
        "当前桌面窗口",
        "列出桌面窗口",
        "控件树",
    ];
    if ZH_PATTERNS.iter().any(|pat| prompt.contains(pat)) {
        return true;
    }
    let lower = prompt.to_ascii_lowercase();
    const EN_PATTERNS: &[&str] = &[
        "control browser",
        "browser control",
        "browser automation",
        "automate browser",
        "open browser",
        "launch browser",
        "browser screenshot",
        "control desktop",
        "desktop control",
        "desktop automation",
        "automate desktop",
        "computer use",
        "cua-driver",
        "cua_driver",
        "get_window_state",
        "invoke_menu",
        "take a screenshot",
        "desktop screenshot",
        "screen capture",
        "ui_tree",
        "list_windows",
    ];
    EN_PATTERNS.iter().any(|pat| lower.contains(pat))
}

/// Returns `true` if any earlier turn in the session already invoked `browser`, `desktop`, or `cua-driver`,
/// keeping follow-up GUI instructions on the built-in `PiAgent` runtime.
#[cfg_attr(not(feature = "codex-harness"), allow(dead_code))]
pub(crate) fn session_uses_native_gui_tools(messages: &[cnx_runtime::Message]) -> bool {
    messages.iter().any(|m| {
        m.tool_calls.as_ref().is_some_and(|calls| {
            calls.iter().any(|tc| {
                matches!(tc.name.as_str(), "browser" | "desktop")
                    || cnx_runtime::cua_env::is_cua_driver_mcp_tool_name(&tc.name)
            })
        }) || m.tool_result.as_ref().is_some_and(|tr| {
            matches!(tr.name.as_str(), "browser" | "desktop")
                || cnx_runtime::cua_env::is_cua_driver_mcp_tool_name(&tr.name)
        })
    })
}

fn cached_open_desktop_window_apps() -> Vec<String> {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    type WindowCache = (Option<(Instant, Vec<String>)>, bool);
    static CACHE: OnceLock<Mutex<WindowCache>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new((None, false)));
    let mut should_spawn = false;
    let mut current = Vec::new();
    if let Ok(mut guard) = cell.lock() {
        if let Some((ts, ref apps)) = guard.0 {
            current = apps.clone();
            if ts.elapsed() >= Duration::from_secs(6) && !guard.1 {
                guard.1 = true;
                should_spawn = true;
            }
        } else if !guard.1 {
            guard.1 = true;
            should_spawn = true;
        }
    }
    if should_spawn {
        std::thread::spawn(move || {
            let mut discovered = Vec::new();
            if let Ok(wins) = cnx_runtime::tools::desktop::list_windows_via_xcap() {
                for w in wins {
                    let name = w.app.trim();
                    if name.is_empty()
                        || name.eq_ignore_ascii_case("codex-native")
                        || name.eq_ignore_ascii_case("Window Server")
                        || name.eq_ignore_ascii_case("Control Center")
                        || name.eq_ignore_ascii_case("Dock")
                    {
                        continue;
                    }
                    if !discovered
                        .iter()
                        .any(|e: &String| e.eq_ignore_ascii_case(name))
                    {
                        discovered.push(name.to_string());
                        if discovered.len() >= 12 {
                            break;
                        }
                    }
                }
            }
            if let Ok(mut guard) = cell.lock() {
                guard.0 = Some((Instant::now(), discovered));
                guard.1 = false;
            }
        });
    }
    current
}

pub(crate) struct DynamicAtSuggestionInputs<'a> {
    pub query: &'a str,
    pub is_zh: bool,
    pub subagents: Option<&'a [cnx_runtime::workspace_context::SubagentProfile]>,
    pub cached_docs: &'a [cnx_runtime::CachedDocEntry],
    pub mcp_resources: Vec<(String, String, cnx_runtime::mcp::McpResourceDescriptor)>,
    pub workspace_symbols: &'a [WorkspaceSymbol],
    pub codex_plugins: Option<&'a cnx_runtime::CodexPluginSnapshot>,
}

pub(crate) fn build_dynamic_at_suggestions(
    inputs: DynamicAtSuggestionInputs<'_>,
) -> Vec<(String, String)> {
    let q_low = inputs.query.trim().to_lowercase();
    let is_zh = inputs.is_zh;
    let mut dyn_hits: Vec<(String, String)> = Vec::new();

    if let Some(subagents) = inputs.subagents {
        for sa in subagents {
            let sa_desc = sa.localized_description(is_zh);
            let matches = q_low.is_empty()
                || crate::workbench::contains_ignore_case(&sa.name, &q_low)
                || crate::workbench::contains_ignore_case(sa_desc, &q_low)
                || ((q_low.starts_with("@agent") || q_low.starts_with("agent"))
                    && crate::workbench::contains_ignore_case(
                        &format!("@agent:{}", sa.name),
                        &q_low,
                    ));
            if matches {
                dyn_hits.push((format!("@agent:{}", sa.name), sa_desc.to_string()));
            }
        }
    }

    for doc in inputs.cached_docs {
        let matches = q_low.is_empty()
            || crate::workbench::contains_ignore_case(&doc.slug, &q_low)
            || crate::workbench::contains_ignore_case(&doc.title, &q_low)
            || crate::workbench::contains_ignore_case(doc.kind_badge(), &q_low)
            || ((q_low.starts_with("@doc") || q_low.starts_with("doc"))
                && crate::workbench::contains_ignore_case(&format!("@doc:{}", doc.slug), &q_low));
        if matches {
            let scope_lbl = if doc.is_workspace_scoped() {
                if is_zh {
                    "项目"
                } else {
                    "workspace"
                }
            } else if is_zh {
                "全局"
            } else {
                "global"
            };
            dyn_hits.push((
                format!("@doc:{}", doc.slug),
                format!("[{} · {}] {}", doc.kind_badge(), scope_lbl, doc.title),
            ));
        }
    }

    for (server_id, _server_name, res) in inputs.mcp_resources {
        let desc = if res.name.is_empty() {
            &res.description
        } else {
            &res.name
        };
        let matches = q_low.is_empty()
            || crate::workbench::contains_ignore_case(server_id.as_str(), &q_low)
            || crate::workbench::contains_ignore_case(&res.uri, &q_low)
            || crate::workbench::contains_ignore_case(desc, &q_low)
            || ((q_low.starts_with("@mcp") || q_low.starts_with("mcp"))
                && crate::workbench::contains_ignore_case(
                    &format!("@mcp:{}:{}", server_id, res.uri),
                    &q_low,
                ));
        if matches {
            dyn_hits.push((format!("@mcp:{}:{}", server_id, res.uri), desc.clone()));
        }
    }

    for sym in filter_workspace_symbols(inputs.workspace_symbols, inputs.query) {
        let tok = format!("@sym:{}:{}:{}", sym.file_path, sym.line, sym.name);
        let desc = format!("{} {} ({}:{})", sym.kind, sym.name, sym.file_path, sym.line);
        dyn_hits.push((tok, desc));
    }

    let live_apps = cached_open_desktop_window_apps();
    for app_name in &live_apps {
        let slug = app_name.replace(' ', "_");
        let tok = format!("@app:{slug}");
        if !q_low.is_empty()
            && (crate::workbench::contains_ignore_case(app_name, &q_low)
                || crate::workbench::contains_ignore_case(&tok, &q_low)
                || q_low.starts_with("app"))
        {
            let desc = if is_zh {
                format!("{app_name} · 当前已打开窗口 (后台操控)")
            } else {
                format!("{app_name} · Live open window (background control)")
            };
            dyn_hits.push((tok, desc));
        }
    }
    for (tok, app_name, dzh, den) in POPULAR_APP_SHORTHANDS {
        let already = dyn_hits
            .iter()
            .any(|(existing, _)| existing.eq_ignore_ascii_case(&format!("@app:{app_name}")));
        if !already
            && !q_low.is_empty()
            && (crate::workbench::contains_ignore_case(tok, &q_low)
                || crate::workbench::contains_ignore_case(app_name, &q_low)
                || q_low.starts_with("app"))
        {
            let desc = if is_zh { *dzh } else { *den };
            dyn_hits.push(((*tok).to_string(), desc.to_string()));
        }
    }

    if let Some(snap) = inputs.codex_plugins {
        for plug in &snap.plugins {
            let tok = format!("@plugin/{}", plug.name);
            let desc = if !plug.manifest.description.trim().is_empty() {
                plug.manifest.description.clone()
            } else if is_zh {
                format!("Codex 插件 · {} 项技能", plug.skills.len())
            } else {
                format!("Codex Plugin · {} skill(s)", plug.skills.len())
            };
            if q_low.is_empty()
                || crate::workbench::contains_ignore_case(&tok, &q_low)
                || crate::workbench::contains_ignore_case(&plug.id, &q_low)
                || crate::workbench::contains_ignore_case(&desc, &q_low)
                || q_low.starts_with("plug")
            {
                dyn_hits.push((tok, desc));
            }
        }
    }

    dyn_hits.truncate(8);
    dyn_hits
}

pub(crate) fn extract_prefixed_mentions(prompt: &str, prefix: &str) -> Vec<String> {
    let mut results = Vec::new();
    for raw_tok in prompt.split_whitespace() {
        let Some(rest) = raw_tok.strip_prefix(prefix) else {
            continue;
        };
        let cleaned = rest.trim_end_matches([',', ';', ')', ']', '"', '\'']);
        if !cleaned.is_empty() && !results.iter().any(|existing| existing == cleaned) {
            results.push(cleaned.to_string());
        }
    }
    results
}

fn extract_targeted_u64_mentions(prompt: &str, prefix: &str) -> Vec<u64> {
    let mut out = Vec::new();
    for raw in extract_prefixed_mentions(prompt, prefix) {
        let trimmed = raw
            .trim()
            .trim_start_matches('#')
            .trim_end_matches([',', '.', ';', ':', ')']);
        if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(num) = trimmed.parse::<u64>() {
            if num > 0 && !out.contains(&num) {
                out.push(num);
                if out.len() >= 3 {
                    break;
                }
            }
        }
    }
    out
}

pub(crate) fn extract_targeted_pr_numbers(prompt: &str) -> Vec<u64> {
    extract_targeted_u64_mentions(prompt, "@pr:")
}

pub(crate) fn extract_targeted_issue_numbers(prompt: &str) -> Vec<u64> {
    extract_targeted_u64_mentions(prompt, "@issue:")
}

pub(crate) fn extract_targeted_commit_refs(prompt: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in extract_prefixed_mentions(prompt, "@commit:") {
        let trimmed = raw.trim().trim_end_matches([',', '.', ';', ':', ')']);
        if trimmed.is_empty() || trimmed.starts_with('-') {
            continue;
        }
        let safe = trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'-' | b'.' | b'/' | b'~' | b'^' | b'@' | b'{' | b'}'
                )
        });
        if safe && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
            if out.len() >= 3 {
                break;
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSymbol {
    pub name: String,
    pub kind: &'static str,
    pub file_path: String,
    pub line: usize,
}

fn parse_symbol_decl(trimmed: &str) -> Option<(&'static str, String)> {
    let mut s = trimmed;
    loop {
        if let Some(rest) = s.strip_prefix("pub(") {
            if let Some(close) = rest.find(')') {
                s = rest[close + 1..].trim_start();
                continue;
            }
        }
        let mut matched_prefix = false;
        for kw in ["pub ", "export ", "default ", "async "] {
            if let Some(rest) = s.strip_prefix(kw) {
                s = rest.trim_start();
                matched_prefix = true;
                break;
            }
        }
        if !matched_prefix {
            break;
        }
    }
    let (kind, rest) = ["fn ", "def ", "func ", "function "]
        .into_iter()
        .find_map(|kw| s.strip_prefix(kw).map(|r| ("fn", r)))
        .or_else(|| {
            [
                "struct ",
                "enum ",
                "trait ",
                "class ",
                "interface ",
                "type ",
            ]
            .into_iter()
            .find_map(|kw| s.strip_prefix(kw).map(|r| ("type", r)))
        })?;
    let name: String = rest
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let first = name.chars().next()?;
    if first.is_ascii_alphabetic() || first == '_' {
        Some((kind, name))
    } else {
        None
    }
}

fn is_symbol_source_file(rel_path: &str) -> bool {
    let Some(ext) = Path::new(rel_path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    ["rs", "ts", "tsx", "js", "jsx", "py", "go"]
        .iter()
        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

fn scan_file_symbols(rel_path: &str, content: &str, out: &mut Vec<WorkspaceSymbol>, limit: usize) {
    if !is_symbol_source_file(rel_path) {
        return;
    }
    for (idx, line) in content.lines().enumerate() {
        if out.len() >= limit {
            break;
        }
        let trimmed = line.trim_start();
        if let Some((kind, name)) = parse_symbol_decl(trimmed) {
            out.push(WorkspaceSymbol {
                name,
                kind,
                file_path: rel_path.to_string(),
                line: idx + 1,
            });
        }
    }
}

pub(crate) fn collect_workspace_symbols_from_files(
    workspace_dir: &Path,
    files: &[String],
    max_symbols: usize,
) -> Vec<WorkspaceSymbol> {
    use std::io::Read;
    const MAX_SYMBOL_FILE_BYTES: u64 = 256 * 1024;
    let mut symbols = Vec::new();
    let mut read_buf = Vec::with_capacity(64 * 1024);
    let mut probe = [0u8; 8192];
    for rel in files {
        if symbols.len() >= max_symbols {
            break;
        }
        if !is_symbol_source_file(rel) {
            continue;
        }
        let full = workspace_dir.join(rel);
        let Ok(mut file) = std::fs::File::open(&full) else {
            continue;
        };
        let Ok(meta) = file.metadata() else {
            continue;
        };
        if meta.len() > MAX_SYMBOL_FILE_BYTES {
            continue;
        }
        let Ok(probe_n) = file.read(&mut probe) else {
            continue;
        };
        if probe[..probe_n].contains(&0) {
            continue;
        }
        read_buf.clear();
        read_buf.extend_from_slice(&probe[..probe_n]);
        if probe_n == probe.len() {
            let remaining = MAX_SYMBOL_FILE_BYTES.saturating_sub(probe_n as u64);
            if (&mut file)
                .take(remaining + 1)
                .read_to_end(&mut read_buf)
                .is_err()
                || read_buf.len() as u64 > MAX_SYMBOL_FILE_BYTES
            {
                continue;
            }
        }
        if let Ok(text) = std::str::from_utf8(&read_buf) {
            scan_file_symbols(rel, text, &mut symbols, max_symbols);
        }
    }
    symbols
}

#[cfg(test)]
pub(crate) fn collect_workspace_symbols(
    workspace_dir: &Path,
    max_symbols: usize,
) -> Vec<WorkspaceSymbol> {
    let files = collect_workspace_files(workspace_dir, 400);
    collect_workspace_symbols_from_files(workspace_dir, &files, max_symbols)
}

pub(crate) fn merge_lsp_symbols(
    mut regex_syms: Vec<WorkspaceSymbol>,
    lsp_syms: &[cnx_runtime::lsp::LspSymbol],
    query: &str,
) -> Vec<WorkspaceSymbol> {
    let q = query.trim().to_lowercase();
    let mut seen: std::collections::HashSet<(String, String, usize)> = regex_syms
        .iter()
        .map(|r| (r.name.clone(), r.file_path.clone(), r.line))
        .collect();
    for sym in lsp_syms {
        if !q.is_empty() && !crate::workbench::contains_ignore_case(&sym.name, &q) {
            continue;
        }
        let kind: &'static str = match sym.kind.as_str() {
            "fn" | "method" | "constructor" => "fn",
            "struct" | "class" | "enum" | "interface" | "type_param" => "type",
            _ => "sym",
        };
        let line = sym.line as usize;
        if seen.insert((sym.name.clone(), sym.file.clone(), line)) {
            regex_syms.push(WorkspaceSymbol {
                name: sym.name.clone(),
                kind,
                file_path: sym.file.clone(),
                line,
            });
        }
    }
    regex_syms
}

pub(crate) fn filter_workspace_symbols<'a>(
    symbols: &'a [WorkspaceSymbol],
    query: &str,
) -> Vec<&'a WorkspaceSymbol> {
    let q = query.trim().to_lowercase();
    let mut scored: Vec<(usize, &'a WorkspaceSymbol)> = symbols
        .iter()
        .filter_map(|sym| {
            let s = score_fuzzy_match_lower(&sym.name, &q)?;
            Some((s, sym))
        })
        .collect();
    scored.sort_by(|(a_s, a), (b_s, b)| a_s.cmp(b_s).then_with(|| a.name.cmp(&b.name)));
    scored.into_iter().take(6).map(|(_, sym)| sym).collect()
}

pub(crate) fn resolve_symbol_mention_snippet(
    workspace_dir: &Path,
    file_path: &str,
    line: usize,
) -> Option<String> {
    use std::io::BufRead;
    const MAX_SNIPPET_SCAN_BYTES: usize = 2 * 1024 * 1024;
    let rel = crate::review::workspace_relative_path(workspace_dir, file_path)?;
    let full = workspace_dir.join(&rel);
    let file = std::fs::File::open(full).ok()?;
    let mut reader = std::io::BufReader::new(file);
    let start = line.saturating_sub(2);
    let stop_after = line.saturating_add(18);
    let mut snippet_lines: Vec<String> = Vec::new();
    let mut line_buf = String::new();
    let mut total_bytes = 0usize;
    let mut idx = 0usize;
    while idx < stop_after && total_bytes <= MAX_SNIPPET_SCAN_BYTES {
        line_buf.clear();
        let read_n = reader.read_line(&mut line_buf).ok()?;
        if read_n == 0 {
            break;
        }
        total_bytes = total_bytes.saturating_add(read_n);
        if idx >= start {
            let trimmed = line_buf.trim_end_matches('\n').trim_end_matches('\r');
            snippet_lines.push(format!("{:>4} | {trimmed}", idx + 1));
        }
        idx += 1;
    }
    if snippet_lines.is_empty() {
        return None;
    }
    let snippet = snippet_lines.join("\n");
    Some(format!("[Symbol context {rel}:L{line}]\n{snippet}"))
}

pub(crate) fn filter_workspace_files<'a>(files: &'a [String], query: &str) -> Vec<&'a str> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return files.iter().map(String::as_str).take(8).collect();
    }
    let mut scored: Vec<(usize, &'a str)> = files
        .iter()
        .filter_map(|path| {
            let basename = path.rsplit('/').next().unwrap_or(path.as_str());
            let base_score = score_fuzzy_match_lower(basename, &normalized);
            let path_score = score_fuzzy_match_lower(path, &normalized).map(|s| s + 50);
            let best = match (base_score, path_score) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => return None,
            };
            Some((best, path.as_str()))
        })
        .collect();
    scored.sort_by(|(a_score, a), (b_score, b)| {
        a_score
            .cmp(b_score)
            .then_with(|| a.len().cmp(&b.len()))
            .then_with(|| a.cmp(b))
    });
    scored.into_iter().take(8).map(|(_, path)| path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_active_mention_recognizes_skill_and_file_tokens() {
        assert_eq!(
            extract_active_mention("$"),
            Some(ActiveMention::Skill {
                token_start: 0,
                query: ""
            })
        );
        assert_eq!(
            extract_active_mention("analyze sales with $office"),
            Some(ActiveMention::Skill {
                token_start: 19,
                query: "office"
            })
        );
        assert_eq!(
            extract_active_mention("please inspect @src/main"),
            Some(ActiveMention::File {
                token_start: 15,
                query: "src/main"
            })
        );
        assert_eq!(
            extract_active_mention("line1\n@Cargo"),
            Some(ActiveMention::File {
                token_start: 6,
                query: "Cargo"
            })
        );

        // Mid-word or separated by whitespace or leading slash command should not trigger
        assert_eq!(extract_active_mention("user@example.com"), None);
        assert_eq!(extract_active_mention("foo$bar"), None);
        assert_eq!(extract_active_mention("$ git status"), None);
        assert_eq!(extract_active_mention("@foo bar"), None);
        assert_eq!(extract_active_mention("/help"), None);
    }

    #[test]
    fn strip_active_mention_preserves_preceding_text_cleanly() {
        assert_eq!(strip_active_mention("$office", 0), "");
        assert_eq!(strip_active_mention("check $office", 6), "check ");
        assert_eq!(strip_active_mention("hello   @main.rs", 8), "hello ");
    }

    #[test]
    fn filter_skills_ranks_prefix_matches_first() {
        let registry = cnx_runtime::SkillRegistry::with_builtin_skills();
        let results = filter_skills(registry.all(), "office");
        assert!(!results.is_empty());
        assert!(results.iter().all(|s| {
            s.id.to_lowercase().contains("office")
                || s.name.to_lowercase().contains("office")
                || s.name_en.to_lowercase().contains("office")
                || s.description.to_lowercase().contains("office")
                || s.description_en.to_lowercase().contains("office")
        }));
        assert!(results[0].id.starts_with("office"));
    }

    #[test]
    fn collect_and_filter_workspace_files_skips_ignored_and_prefers_basename() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("target")).unwrap();
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]").unwrap();
        std::fs::write(dir.path().join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(dir.path().join("src/main_helper.rs"), "").unwrap();
        std::fs::write(dir.path().join("target/ignored.rs"), "").unwrap();
        std::fs::write(dir.path().join(".git/config"), "").unwrap();

        let files = collect_workspace_files(dir.path(), 100);
        assert_eq!(
            files,
            vec!["Cargo.toml", "src/main.rs", "src/main_helper.rs"]
        );

        let matched = filter_workspace_files(&files, "main");
        assert_eq!(matched[0], "src/main.rs");
        assert!(matched.contains(&"src/main_helper.rs"));
    }

    #[test]
    fn filters_and_extracts_virtual_context_mentions() {
        assert!(VIRTUAL_MENTIONS.len() >= 17);
        assert_eq!(filter_virtual_mentions("").len(), VIRTUAL_MENTIONS.len());
        let hits = filter_virtual_mentions("term");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].token, "@terminal");
        let browser_hits = filter_virtual_mentions("Browser");
        assert!(browser_hits.iter().any(|h| h.token == "@browser"));
        let chrome_hits = filter_virtual_mentions("chrome");
        assert!(chrome_hits.iter().any(|h| h.token == "@chrome"));
        let extracted = extract_virtual_mentions_from_prompt(
            "Look at @diff, @staged, @branch, @clipboard, @terminal, @Browser, @Chrome, @Computer and @docs please",
        );
        assert_eq!(
            extracted,
            vec![
                "@diff",
                "@staged",
                "@branch",
                "@clipboard",
                "@terminal",
                "@docs",
                "@browser",
                "@chrome",
                "@computer"
            ]
        );
        assert!(prompt_requests_browser_focus(
            "Use @Browser to reproduce login bug"
        ));
        assert!(prompt_requests_browser_focus(
            "Attach @Chrome to inspect dashboard"
        ));
        assert!(prompt_requests_chrome_bridge("Check @Chrome tab"));
        assert!(prompt_requests_browser_focus("@Browser打开百度并截图"));
        assert!(prompt_requests_chrome_bridge("请用@Chrome，查看当前标签页"));
        assert!(!prompt_requests_browser_focus(
            "Email dev@browser.com for access"
        ));
        assert!(prompt_requests_computer_use("Check @Computer layout"));
        assert!(prompt_requests_computer_use("用@Computer截屏看看当前窗口"));
        assert!(prompt_requests_computer_use("@Desktop，列出所有窗口"));
        assert!(prompt_requests_computer_use("Inspect @app:Simulator state"));
        assert!(prompt_requests_computer_use("Sync @Figma design tokens"));
        assert_eq!(
            extract_targeted_desktop_apps(
                "Drive @Notes，@Figma打开设计稿 and @app:Google_Chrome查看页面"
            ),
            vec![
                "Notes".to_string(),
                "Figma".to_string(),
                "Google Chrome".to_string()
            ]
        );
        assert!(prompt_requests_native_gui_automation(
            "帮我控制浏览器打开 https://example.com"
        ));
        assert!(prompt_requests_native_gui_automation("请控制桌面截个屏"));
        assert!(prompt_requests_native_gui_automation(
            "Use computer use to inspect window"
        ));
        assert!(!prompt_requests_native_gui_automation(
            "Refactor cargo workspace dependencies"
        ));
    }

    #[test]
    fn collects_and_filters_workspace_symbols() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/app.rs"),
            "pub struct Runner {}\npub fn dispatch_task() {}\n",
        )
        .unwrap();
        let syms = collect_workspace_symbols(dir.path(), 50);
        assert!(syms.iter().any(|s| s.name == "Runner" && s.kind == "type"));
        assert!(syms
            .iter()
            .any(|s| s.name == "dispatch_task" && s.kind == "fn"));
        let filtered = filter_workspace_symbols(&syms, "dispatch");
        assert_eq!(filtered[0].name, "dispatch_task");
    }

    #[test]
    fn fuzzy_match_handles_ascii_and_unicode_and_merge_lsp_dedups() {
        assert_eq!(score_fuzzy_match_lower("MainView.rs", "main"), Some(7));
        assert_eq!(score_fuzzy_match_lower("中文组件", "组件"), Some(106));
        assert_eq!(score_fuzzy_match_lower("alpha_beta", "zz"), None);

        let existing = vec![WorkspaceSymbol {
            name: "Runner".into(),
            kind: "type",
            file_path: "src/app.rs".into(),
            line: 1,
        }];
        let lsp = vec![
            cnx_runtime::lsp::LspSymbol {
                name: "Runner".into(),
                kind: "struct".into(),
                file: "src/app.rs".into(),
                line: 1,
                col: 1,
            },
            cnx_runtime::lsp::LspSymbol {
                name: "DispatchTask".into(),
                kind: "fn".into(),
                file: "src/app.rs".into(),
                line: 2,
                col: 1,
            },
        ];
        let merged = merge_lsp_symbols(existing, &lsp, "");
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[1].name, "DispatchTask");
    }

    #[test]
    fn targeted_pr_issue_commit_mentions_validate_and_block_flag_injection() {
        let prompt = "Check @pr:42 and @pr:#42 and @pr:abc @issue:18 @issue:-1 @issue:0 @commit:HEAD~2 @commit:--exec=evil @commit:main..feat";
        assert_eq!(extract_targeted_pr_numbers(prompt), vec![42]);
        assert_eq!(extract_targeted_issue_numbers(prompt), vec![18]);
        assert_eq!(
            extract_targeted_commit_refs(prompt),
            vec!["HEAD~2".to_string(), "main..feat".to_string()]
        );
    }

    #[test]
    fn symbol_collection_skips_non_code_and_snippet_streams_window() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("README.md"),
            "pub fn fake_doc_symbol() {}\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("src/bin.rs"), b"pub fn bad()\0 {}\n").unwrap();
        let mut src = String::from("// line 1\npub fn target_fn() {}\n// line 3\n");
        for i in 4..=40 {
            src.push_str(&format!("// line {i}\n"));
        }
        std::fs::write(dir.path().join("src/mod.rs"), &src).unwrap();

        let files = vec![
            "README.md".to_string(),
            "src/bin.rs".to_string(),
            "src/mod.rs".to_string(),
        ];
        let syms = collect_workspace_symbols_from_files(dir.path(), &files, 20);
        assert_eq!(syms.len(), 1);
        assert_eq!(syms[0].name, "target_fn");
        assert_eq!(syms[0].line, 2);

        let snippet = resolve_symbol_mention_snippet(dir.path(), "src/mod.rs", 2).unwrap();
        assert!(snippet.contains("   1 | // line 1"));
        assert!(snippet.contains("   2 | pub fn target_fn() {}"));
        assert!(!snippet.contains("line 30"));
    }
}
