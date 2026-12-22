use crate::projects;
use cnx_runtime::Session;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteAction {
    NewTask,
    NewWorktree,
    TogglePlanMode,
    ToggleConversationOnly,
    ToggleReview,
    ToggleTerminal,
    OpenSettings,
    CompactSession,
    PopoutDiff,
    PopoutThread,
    ToggleDetachTerminal,
    ToggleDetachSidePane,
    CycleIslandFocus,
    OpenInIde,
    OpenInNewWindow,
    SetSandbox(cnx_runtime::SandboxMode),
    SetReasoning(cnx_runtime::ReasoningEffort),
    ToggleFastMode,
    RunDoctor,
    TogglePerformanceHud,
    CopyDebugInfo,
    ShowShortcuts,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    DuplicateThread,
    OpenAdvancedGitTools,
    OpenMoreGitHubTools,
    OpenEngineeringTools,
    ToggleMoreFileTools,
    CloneGitHubRepo,
    OpenWorkspaceMaintenance(PaletteWorkspaceMaintenance),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteWorkspaceMaintenance {
    EnvEditor,
    WorkspaceStats,
    Dependencies,
    BuildCaches,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteItemKind {
    Action(PaletteAction),
    Model { key: String },
    Branch { name: String },
    Thread { root: PathBuf, session_id: String },
    SlashCommand { cmd: String },
    Prompt { name: String },
    Skill { id: String },
    CloneGitHub { url: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub badge: String,
    pub kind: PaletteItemKind,
}

fn find_ascii_case_insensitive(haystack: &str, needle_lower_ascii: &str) -> Option<usize> {
    let n_bytes = needle_lower_ascii.as_bytes();
    if n_bytes.is_empty() {
        return Some(0);
    }
    let h_bytes = haystack.as_bytes();
    if h_bytes.len() < n_bytes.len() {
        return None;
    }
    let first_lower = n_bytes[0];
    let first_upper = first_lower.to_ascii_uppercase();
    for i in 0..=h_bytes.len() - n_bytes.len() {
        let b = h_bytes[i];
        if (b == first_lower || b == first_upper)
            && h_bytes[i..i + n_bytes.len()].eq_ignore_ascii_case(n_bytes)
            && haystack.is_char_boundary(i)
        {
            return Some(i);
        }
    }
    None
}

fn fuzzy_score_lower(haystack: &str, q_lower: &str) -> Option<i32> {
    if q_lower.is_empty() {
        return Some(0);
    }
    if q_lower.is_ascii() && haystack.is_ascii() {
        if haystack.len() == q_lower.len() && haystack.eq_ignore_ascii_case(q_lower) {
            return Some(100);
        }
        if let Some(pos) = find_ascii_case_insensitive(haystack, q_lower) {
            return Some(if pos == 0 { 80 } else { 60 });
        }
        let mut qi = q_lower.bytes();
        let mut current = qi.next()?;
        for hb in haystack.bytes() {
            if hb.to_ascii_lowercase() == current {
                match qi.next() {
                    Some(next) => current = next,
                    None => return Some(30),
                }
            }
        }
        return None;
    }

    let h = haystack.to_lowercase();
    if h == q_lower {
        return Some(100);
    }
    if h.starts_with(q_lower) {
        return Some(80);
    }
    if h.contains(q_lower) {
        return Some(60);
    }
    let mut qi = q_lower.chars();
    let mut current = qi.next()?;
    for hc in h.chars() {
        if hc == current {
            match qi.next() {
                Some(next) => current = next,
                None => return Some(30),
            }
        }
    }
    None
}

fn best_fuzzy_score_lower(fields: &[&str], q_lower: &str) -> Option<i32> {
    if q_lower.is_empty() {
        return Some(0);
    }
    let mut best: Option<i32> = None;
    for &field in fields {
        if field.is_empty() {
            continue;
        }
        if let Some(score) = fuzzy_score_lower(field, q_lower) {
            best = Some(best.map_or(score, |prev| prev.max(score)));
        }
    }
    if best.is_some() || !q_lower.contains(' ') {
        return best;
    }
    let joined = fields
        .iter()
        .copied()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    fuzzy_score_lower(&joined, q_lower)
}

fn first_matching_snippet(session: &Session, query_lower: &str) -> Option<String> {
    if query_lower.is_empty() {
        return None;
    }
    let ascii_query = query_lower.is_ascii();
    for msg in session.messages.iter().rev() {
        let match_pos = if ascii_query {
            find_ascii_case_insensitive(&msg.content, query_lower)
        } else {
            let lower = msg.content.to_lowercase();
            lower.find(query_lower).and_then(|byte_idx| {
                let char_offset = lower[..byte_idx].chars().count();
                msg.content.char_indices().nth(char_offset).map(|(i, _)| i)
            })
        };
        if let Some(pos) = match_pos {
            let mut start_byte = pos.saturating_sub(24);
            while start_byte > 0 && !msg.content.is_char_boundary(start_byte) {
                start_byte -= 1;
            }
            let excerpt: String = msg.content[start_byte..].chars().take(72).collect();
            return Some(excerpt.replace(['\n', '\r'], " "));
        }
    }
    None
}

pub fn builtin_palette_actions(is_zh: bool) -> Vec<PaletteItem> {
    let tr = |zh: &'static str, en: &'static str| if is_zh { zh } else { en };
    let mut items = vec![
        PaletteItem {
            id: "act-new".into(),
            title: tr("新建任务", "New Task").into(),
            subtitle: format!(
                "/new · {}",
                crate::ui_primitives::shortcut_label("⌘N", "Ctrl+N")
            ),
            badge: tr("操作", "Action").into(),
            kind: PaletteItemKind::Action(PaletteAction::NewTask),
        },
        PaletteItem {
            id: "act-wt".into(),
            title: tr("新建 Worktree 隔离线程", "New Worktree Thread").into(),
            subtitle: "/worktree".into(),
            badge: "Git".into(),
            kind: PaletteItemKind::Action(PaletteAction::NewWorktree),
        },
        PaletteItem {
            id: "act-plan".into(),
            title: tr("切换只读计划模式 (Plan Mode)", "Toggle Plan Mode").into(),
            subtitle: format!(
                "/plan · {}",
                crate::ui_primitives::shortcut_label("⌘⇧P", "Ctrl+Shift+P")
            ),
            badge: tr("模式", "Mode").into(),
            kind: PaletteItemKind::Action(PaletteAction::TogglePlanMode),
        },
        PaletteItem {
            id: "act-conversation-only".into(),
            title: tr(
                "一键纯对话专注模式（隐藏/恢复双侧栏）",
                "Toggle Conversation-Only Focus Mode",
            )
            .into(),
            subtitle: crate::ui_primitives::shortcut_label(
                "⌘⇧O · Ctrl+X O",
                "Ctrl+Shift+O · Ctrl+X O",
            )
            .into(),
            badge: tr("专注", "Focus").into(),
            kind: PaletteItemKind::Action(PaletteAction::ToggleConversationOnly),
        },
        PaletteItem {
            id: "act-review".into(),
            title: tr("打开/关闭 Diff 审查面板", "Toggle Diff Review Panel").into(),
            subtitle: format!(
                "/review · {}",
                crate::ui_primitives::shortcut_label("⌘⇧D", "Ctrl+Shift+D")
            ),
            badge: tr("面板", "Panel").into(),
            kind: PaletteItemKind::Action(PaletteAction::ToggleReview),
        },
        PaletteItem {
            id: "act-term".into(),
            title: tr("打开/关闭 PTY 终端抽屉", "Toggle PTY Terminal Drawer").into(),
            subtitle: crate::ui_primitives::shortcut_label("⌘J", "Ctrl+J").into(),
            badge: tr("终端", "Terminal").into(),
            kind: PaletteItemKind::Action(PaletteAction::ToggleTerminal),
        },
        PaletteItem {
            id: "act-compact".into(),
            title: tr(
                "压缩当前对话上下文 (/compact)",
                "Compact Context (/compact)",
            )
            .into(),
            subtitle: tr("释放上下文窗口并降低费用", "Free context window tokens").into(),
            badge: tr("会话", "Session").into(),
            kind: PaletteItemKind::Action(PaletteAction::CompactSession),
        },
        PaletteItem {
            id: "act-popout-diff".into(),
            title: tr("弹出独立 Diff 审查窗口", "Pop out Diff Window").into(),
            subtitle: tr(
                "适合双屏对比代码修改",
                "Open workspace diff in a separate window",
            )
            .into(),
            badge: tr("窗口", "Window").into(),
            kind: PaletteItemKind::Action(PaletteAction::PopoutDiff),
        },
        PaletteItem {
            id: "act-popout-thread".into(),
            title: tr("弹出独立对话记录窗口", "Pop out Thread Transcript").into(),
            subtitle: tr(
                "在新窗口独立查看当前会话",
                "View active thread in a standalone window",
            )
            .into(),
            badge: tr("窗口", "Window").into(),
            kind: PaletteItemKind::Action(PaletteAction::PopoutThread),
        },
        PaletteItem {
            id: "act-detach-terminal".into(),
            title: tr("撕离 / 归位独立终端窗口", "Tear Off / Dock Terminal Window").into(),
            subtitle: crate::ui_primitives::default_detach_terminal_combo().into(),
            badge: tr("窗口", "Window").into(),
            kind: PaletteItemKind::Action(PaletteAction::ToggleDetachTerminal),
        },
        PaletteItem {
            id: "act-detach-side-pane".into(),
            title: tr(
                "撕离 / 归位独立检视窗口",
                "Tear Off / Dock Inspector Window",
            )
            .into(),
            subtitle: crate::ui_primitives::default_detach_review_combo().into(),
            badge: tr("窗口", "Window").into(),
            kind: PaletteItemKind::Action(PaletteAction::ToggleDetachSidePane),
        },
        PaletteItem {
            id: "act-cycle-island-focus".into(),
            title: tr(
                "在对话岛 / 终端岛 / 检视岛之间切换焦点",
                "Cycle Focus Across Workbench Islands",
            )
            .into(),
            subtitle: crate::ui_primitives::default_focus_next_island_combo().into(),
            badge: tr("导航", "Nav").into(),
            kind: PaletteItemKind::Action(PaletteAction::CycleIslandFocus),
        },
        PaletteItem {
            id: "act-ide".into(),
            title: tr(
                "在访达 / IDE 中打开当前目录",
                "Reveal / Open Workspace Externally",
            )
            .into(),
            subtitle: tr(
                "支持 Cursor / VS Code / Zed / Finder",
                "Cursor / VS Code / Zed / Finder",
            )
            .into(),
            badge: tr("外部", "External").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenInIde),
        },
        PaletteItem {
            id: "act-new-window".into(),
            title: tr("在新窗口打开当前工作区", "Open Workspace in New Window").into(),
            subtitle: tr(
                "启动独立多窗口实例 (--new-window)",
                "Launch independent desktop window (--new-window)",
            )
            .into(),
            badge: tr("窗口", "Window").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenInNewWindow),
        },
        PaletteItem {
            id: "act-clone-github-repo".into(),
            title: tr("从 GitHub 克隆项目", "Clone GitHub Repository").into(),
            subtitle: tr(
                "克隆远程 GitHub 仓库并作为项目打开",
                "Clone a remote GitHub repo and open as project",
            )
            .into(),
            badge: "GitHub".into(),
            kind: PaletteItemKind::Action(PaletteAction::CloneGitHubRepo),
        },
        PaletteItem {
            id: "act-fast-mode".into(),
            title: tr(
                "切换 Fast Mode (优先级加速通道)",
                "Cycle Fast Mode (service_tier)",
            )
            .into(),
            subtitle: "/fast · Auto / Fast (priority) / Flex".into(),
            badge: tr("速度", "Speed").into(),
            kind: PaletteItemKind::Action(PaletteAction::ToggleFastMode),
        },
        PaletteItem {
            id: "act-doctor".into(),
            title: tr(
                "运行环境健康体检 (/doctor)",
                "Run Environment Doctor (/doctor)",
            )
            .into(),
            subtitle: tr(
                "检查 Sandbox / Git / gh / 凭据 / 缓存体积",
                "Inspect Sandbox, Git, gh, Keychain & cache health",
            )
            .into(),
            badge: tr("诊断", "Doctor").into(),
            kind: PaletteItemKind::Action(PaletteAction::RunDoctor),
        },
        PaletteItem {
            id: "act-toggle-perf-hud".into(),
            title: tr(
                "切换性能调试浮层 (FPS / 帧耗时 / 掉帧率)",
                "Toggle Performance HUD (FPS / Frame Time / Drops)",
            )
            .into(),
            subtitle: tr(
                "排查卡顿时查看实时帧耗时、P95 与 GPU/CPU/内存",
                "Inspect live frame time, P95, drops, and GPU/CPU/memory",
            )
            .into(),
            badge: tr("调试", "Debug").into(),
            kind: PaletteItemKind::Action(PaletteAction::TogglePerformanceHud),
        },
        PaletteItem {
            id: "act-copy-debug-info".into(),
            title: tr("复制调试信息到剪贴板", "Copy Debug Info to Clipboard").into(),
            subtitle: tr(
                "应用版本、渲染后端、显示器刷新率、最近日志与脱敏环境报告",
                "App version, renderer, display refresh, log tail, and redacted env report",
            )
            .into(),
            badge: tr("调试", "Debug").into(),
            kind: PaletteItemKind::Action(PaletteAction::CopyDebugInfo),
        },
        PaletteItem {
            id: "act-settings".into(),
            title: tr("打开设置", "Open Settings").into(),
            subtitle: format!(
                "/settings · {}",
                crate::ui_primitives::shortcut_label("⌘,", "Ctrl+,")
            ),
            badge: tr("系统", "App").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenSettings),
        },
        PaletteItem {
            id: "act-shortcuts".into(),
            title: tr("快捷键速查表", "Keyboard Shortcuts Cheat Sheet").into(),
            subtitle: crate::ui_primitives::shortcut_label("⌘/", "Ctrl+/").into(),
            badge: tr("帮助", "Help").into(),
            kind: PaletteItemKind::Action(PaletteAction::ShowShortcuts),
        },
        PaletteItem {
            id: "act-zoom-in".into(),
            title: tr("放大界面字号 (Zoom In)", "Zoom In UI Font").into(),
            subtitle: crate::ui_primitives::shortcut_label("⌘=", "Ctrl+=").into(),
            badge: tr("视图", "View").into(),
            kind: PaletteItemKind::Action(PaletteAction::ZoomIn),
        },
        PaletteItem {
            id: "act-zoom-out".into(),
            title: tr("缩小界面字号 (Zoom Out)", "Zoom Out UI Font").into(),
            subtitle: crate::ui_primitives::shortcut_label("⌘-", "Ctrl+-").into(),
            badge: tr("视图", "View").into(),
            kind: PaletteItemKind::Action(PaletteAction::ZoomOut),
        },
        PaletteItem {
            id: "act-zoom-reset".into(),
            title: tr("重置默认字号 (Zoom Reset)", "Reset UI Font Size").into(),
            subtitle: crate::ui_primitives::shortcut_label("⌘0", "Ctrl+0").into(),
            badge: tr("视图", "View").into(),
            kind: PaletteItemKind::Action(PaletteAction::ZoomReset),
        },
        PaletteItem {
            id: "act-duplicate-thread".into(),
            title: tr("克隆当前对话线程", "Clone Current Thread").into(),
            subtitle: tr(
                "复制当前会话消息并打开独立副本",
                "Duplicate current session into a new thread",
            )
            .into(),
            badge: tr("线程", "Thread").into(),
            kind: PaletteItemKind::Action(PaletteAction::DuplicateThread),
        },
        PaletteItem {
            id: "act-advanced-git-tools".into(),
            title: tr("打开高级 Git 工具", "Open Advanced Git Tools").into(),
            subtitle: tr(
                "Bisect、Compare、身份签名、大文件体检、Tags/Remotes",
                "Bisect, Compare, Identity, Bloat Scan, Tags & Remotes",
            )
            .into(),
            badge: "Git".into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenAdvancedGitTools),
        },
        PaletteItem {
            id: "act-more-github-tools".into(),
            title: tr("打开更多 GitHub 工具", "Open More GitHub Tools").into(),
            subtitle: tr(
                "Releases、安全告警、全局检索、Deployments、Rulesets、Insights",
                "Releases, Security Alerts, Search, Deployments, Rulesets, Insights",
            )
            .into(),
            badge: "GitHub".into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenMoreGitHubTools),
        },
        PaletteItem {
            id: "act-engineering-tools".into(),
            title: tr(
                "打开工程工具 (质量/Flaky/Tasks)",
                "Open Engineering Tools (Checks/Flaky/Tasks)",
            )
            .into(),
            subtitle: tr(
                "工作区质量检查、Flaky 复现与任务自动发现",
                "Quality checks, Flaky Repeat Runner, and Workspace Tasks",
            )
            .into(),
            badge: tr("工程", "Tools").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenEngineeringTools),
        },
        PaletteItem {
            id: "act-toggle-more-file-tools".into(),
            title: tr("切换文件高级工具栏", "Toggle More File Tools").into(),
            subtitle: tr(
                "双文件对比、剪贴板 Diff、Hex/SHA-256 与重命名/.gitignore",
                "Diff Base/Clipboard, Hex/SHA-256, Rename & .gitignore tools",
            )
            .into(),
            badge: tr("文件", "Files").into(),
            kind: PaletteItemKind::Action(PaletteAction::ToggleMoreFileTools),
        },
        PaletteItem {
            id: "act-workspace-env-editor".into(),
            title: tr(
                "打开维护工具：.env 编辑器",
                "Maintenance: Masked .env Editor",
            )
            .into(),
            subtitle: tr(
                "按需打开脱敏环境变量编辑器",
                "Open masked environment editor on demand",
            )
            .into(),
            badge: tr("维护", "Maintenance").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenWorkspaceMaintenance(
                PaletteWorkspaceMaintenance::EnvEditor,
            )),
        },
        PaletteItem {
            id: "act-workspace-stats".into(),
            title: tr(
                "打开维护工具：代码统计",
                "Maintenance: Workspace LOC & Stats",
            )
            .into(),
            subtitle: tr(
                "统计代码行数与大文件",
                "Count workspace lines and large files",
            )
            .into(),
            badge: tr("维护", "Maintenance").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenWorkspaceMaintenance(
                PaletteWorkspaceMaintenance::WorkspaceStats,
            )),
        },
        PaletteItem {
            id: "act-workspace-deps".into(),
            title: tr(
                "打开维护工具：依赖清单",
                "Maintenance: Manifest Dependencies",
            )
            .into(),
            subtitle: tr(
                "检查依赖清单与过时项",
                "Inspect manifests and outdated dependencies",
            )
            .into(),
            badge: tr("维护", "Maintenance").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenWorkspaceMaintenance(
                PaletteWorkspaceMaintenance::Dependencies,
            )),
        },
        PaletteItem {
            id: "act-workspace-caches".into(),
            title: tr("打开维护工具：构建缓存", "Maintenance: Build Caches").into(),
            subtitle: tr("扫描并清理构建缓存", "Scan and clean build caches").into(),
            badge: tr("维护", "Maintenance").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenWorkspaceMaintenance(
                PaletteWorkspaceMaintenance::BuildCaches,
            )),
        },
    ];

    for mode in cnx_runtime::SandboxMode::ALL {
        let lbl = if is_zh {
            mode.label_zh()
        } else {
            mode.label_en()
        };
        items.push(PaletteItem {
            id: format!("act-sandbox-{mode:?}"),
            title: format!("{} {lbl}", tr("切换沙箱:", "Sandbox:")),
            subtitle: tr("OS 级文件与网络策略", "OS-level execution sandbox").into(),
            badge: tr("沙箱", "Sandbox").into(),
            kind: PaletteItemKind::Action(PaletteAction::SetSandbox(mode)),
        });
    }

    for effort in cnx_runtime::ReasoningEffort::ALL {
        let lbl = if is_zh {
            effort.label_zh()
        } else {
            effort.label_en()
        };
        items.push(PaletteItem {
            id: format!("act-effort-{effort:?}"),
            title: format!("{} {lbl}", tr("思考深度:", "Reasoning Effort:")),
            subtitle: tr("调整模型推理开销", "Adjust reasoning depth").into(),
            badge: tr("推理", "Effort").into(),
            kind: PaletteItemKind::Action(PaletteAction::SetReasoning(effort)),
        });
    }

    items
}

#[cfg(test)]
pub fn search_palette_items(
    query: &str,
    is_zh: bool,
    models: &[(String, String)],
    branches: &[String],
    project_groups: &[projects::ProjectTreeGroup],
    loaded_sessions: &HashMap<PathBuf, Vec<&Session>>,
) -> Vec<PaletteItem> {
    search_palette_items_extended(
        query,
        is_zh,
        models,
        branches,
        project_groups,
        loaded_sessions,
        &[],
        &[],
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
pub fn search_palette_items_extended(
    query: &str,
    is_zh: bool,
    models: &[(String, String)],
    branches: &[String],
    project_groups: &[projects::ProjectTreeGroup],
    loaded_sessions: &HashMap<PathBuf, Vec<&Session>>,
    slash_commands: &[crate::workbench::slash_commands::SlashCommandSpec],
    custom_prompts: &[cnx_runtime::CustomPromptTemplate],
    skills: &[cnx_runtime::Skill],
) -> Vec<PaletteItem> {
    let q = query.trim();
    let q_lower = q.to_lowercase();
    let mut scored: Vec<(i32, PaletteItem)> = Vec::new();

    if let Some((url, slug)) = crate::github::detect_github_clone_url(q) {
        let title = if is_zh {
            format!("从 GitHub 克隆 {slug}")
        } else {
            format!("Clone {slug} from GitHub")
        };
        scored.push((
            10_000,
            PaletteItem {
                id: format!("gh-clone-{slug}"),
                title,
                subtitle: url.clone(),
                badge: "GitHub".into(),
                kind: PaletteItemKind::CloneGitHub { url },
            },
        ));
    }

    for item in builtin_palette_actions(is_zh) {
        let score = if item.subtitle.is_empty() {
            fuzzy_score_lower(&item.title, &q_lower)
        } else {
            best_fuzzy_score_lower(&[&item.title, &item.subtitle], &q_lower)
        };
        if let Some(s) = score {
            scored.push((s + 10, item));
        }
    }

    for (key, label) in models {
        if let Some(s) = fuzzy_score_lower(label, &q_lower) {
            scored.push((
                s + 5,
                PaletteItem {
                    id: format!("pal-model-{key}"),
                    title: format!("{} {label}", if is_zh { "切换模型:" } else { "Model:" }),
                    subtitle: key.clone(),
                    badge: if is_zh { "模型" } else { "Model" }.into(),
                    kind: PaletteItemKind::Model { key: key.clone() },
                },
            ));
        }
    }

    for branch in branches {
        if let Some(s) = fuzzy_score_lower(branch, &q_lower) {
            scored.push((
                s,
                PaletteItem {
                    id: format!("pal-branch-{branch}"),
                    title: format!("{} {branch}", if is_zh { "切换分支:" } else { "Checkout:" }),
                    subtitle: "git checkout".into(),
                    badge: "Branch".into(),
                    kind: PaletteItemKind::Branch {
                        name: branch.clone(),
                    },
                },
            ));
        }
    }

    // Cross-project threads & message full-text search
    for group in project_groups {
        if let Some(sessions) = loaded_sessions.get(&group.root) {
            for session in sessions {
                if session.messages.is_empty() || session.archived {
                    continue;
                }
                let title_score = fuzzy_score_lower(&session.title, &q_lower);
                let snippet = if title_score.is_none() && q_lower.len() >= 2 {
                    first_matching_snippet(session, &q_lower)
                } else {
                    None
                };
                if let Some(best) = title_score.or_else(|| snippet.as_ref().map(|_| 45)) {
                    let sub = match snippet {
                        Some(sn) => format!("{} · {sn}", group.name),
                        None => group.name.clone(),
                    };
                    scored.push((
                        best,
                        PaletteItem {
                            id: format!("pal-thread-{}-{}", group.root.display(), session.id),
                            title: session.title.clone(),
                            subtitle: sub,
                            badge: if is_zh { "线程" } else { "Thread" }.into(),
                            kind: PaletteItemKind::Thread {
                                root: group.root.clone(),
                                session_id: session.id.clone(),
                            },
                        },
                    ));
                }
            }
        } else {
            for thread in &group.threads {
                if thread.archived {
                    continue;
                }
                if let Some(s) = best_fuzzy_score_lower(&[&thread.title, &group.name], &q_lower) {
                    scored.push((
                        s,
                        PaletteItem {
                            id: format!("pal-thread-{}-{}", group.root.display(), thread.id),
                            title: thread.title.clone(),
                            subtitle: group.name.clone(),
                            badge: if is_zh { "线程" } else { "Thread" }.into(),
                            kind: PaletteItemKind::Thread {
                                root: group.root.clone(),
                                session_id: thread.id.clone(),
                            },
                        },
                    ));
                }
            }
        }
    }

    // Slash commands (/cmd), custom prompts, and skills ($skill)
    let slash_q = q_lower.strip_prefix('/').unwrap_or(&q_lower);
    for spec in slash_commands {
        let summary = if is_zh {
            spec.summary_zh
        } else {
            spec.summary_en
        };
        let alias_best = spec
            .aliases
            .iter()
            .filter_map(|al| {
                fuzzy_score_lower(al, &q_lower).or_else(|| {
                    (!slash_q.is_empty())
                        .then(|| fuzzy_score_lower(al.trim_start_matches('/'), slash_q))
                        .flatten()
                })
            })
            .max();
        let slash_hit = if q_lower.starts_with('/') {
            if slash_q.is_empty() {
                Some(0)
            } else {
                fuzzy_score_lower(spec.name, slash_q)
            }
        } else {
            None
        };
        let hit = best_fuzzy_score_lower(&[spec.name, summary], &q_lower)
            .into_iter()
            .chain(alias_best)
            .chain(slash_hit)
            .max();
        if let Some(s) = hit {
            let bonus = if q_lower.starts_with('/') { 18 } else { 4 };
            scored.push((
                s + bonus,
                PaletteItem {
                    id: format!("pal-slash-{}", spec.name),
                    title: format!("/{}", spec.name),
                    subtitle: format!("{} · {}", spec.usage, summary),
                    badge: if is_zh { "命令" } else { "Slash" }.into(),
                    kind: PaletteItemKind::SlashCommand {
                        cmd: spec.name.to_string(),
                    },
                },
            ));
        }
    }

    for tmpl in custom_prompts {
        let desc = tmpl.localized_description(is_zh);
        if let Some(s) = best_fuzzy_score_lower(&[&tmpl.name, desc], &q_lower) {
            scored.push((
                s + 6,
                PaletteItem {
                    id: format!("pal-prompt-{}", tmpl.name),
                    title: format!("Prompt: {}", tmpl.name),
                    subtitle: if desc.is_empty() {
                        tmpl.path.display().to_string()
                    } else {
                        desc.to_string()
                    },
                    badge: if is_zh { "模板" } else { "Prompt" }.into(),
                    kind: PaletteItemKind::Prompt {
                        name: tmpl.name.clone(),
                    },
                },
            ));
        }
    }

    let skill_q = q_lower.strip_prefix('$').unwrap_or(&q_lower);
    for skill in skills {
        let display_name = if is_zh {
            &skill.name
        } else if !skill.name_en.trim().is_empty() {
            &skill.name_en
        } else {
            &skill.name
        };
        let desc = if is_zh {
            &skill.description
        } else if !skill.description_en.trim().is_empty() {
            &skill.description_en
        } else {
            &skill.description
        };
        let hit = best_fuzzy_score_lower(&[&skill.id, &skill.name, &skill.name_en, desc], &q_lower)
            .or_else(|| {
                q_lower
                    .starts_with('$')
                    .then(|| fuzzy_score_lower(&skill.id, skill_q))
                    .flatten()
            });
        if let Some(s) = hit {
            let bonus = if q_lower.starts_with('$') { 18 } else { 4 };
            scored.push((
                s + bonus,
                PaletteItem {
                    id: format!("pal-skill-{}", skill.id),
                    title: format!("${} · {}", skill.id, display_name),
                    subtitle: desc.clone(),
                    badge: if is_zh { "技能" } else { "Skill" }.into(),
                    kind: PaletteItemKind::Skill {
                        id: skill.id.clone(),
                    },
                },
            ));
        }
    }

    let cmp_scored = |a: &(i32, PaletteItem), b: &(i32, PaletteItem)| {
        b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title))
    };
    if scored.len() > 24 {
        scored.select_nth_unstable_by(24, cmp_scored);
        scored.truncate(24);
    }
    scored.sort_by(cmp_scored);
    scored.into_iter().map(|(_, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_palette_matches_actions_and_cross_project_message_text() {
        let root_a = PathBuf::from("/proj/alpha");
        let mut s = Session::new("s1", "API Refactor");
        s.messages
            .push(cnx_runtime::Message::user("Fix postgres pool timeout"));
        let mut map = HashMap::new();
        map.insert(root_a.clone(), vec![&s]);

        let groups = vec![projects::ProjectTreeGroup {
            root: root_a.clone(),
            name: "alpha".into(),
            is_active: true,
            exists_on_disk: true,
            threads: Vec::new(),
        }];

        let hits = search_palette_items("postgres", false, &[], &[], &groups, &map);
        assert!(hits.iter().any(|h| matches!(
            &h.kind,
            PaletteItemKind::Thread { root, session_id } if root == &root_a && session_id == "s1"
        )));

        let plan_hits = search_palette_items("plan mode", false, &[], &[], &groups, &map);
        assert!(plan_hits.iter().any(|h| matches!(
            h.kind,
            PaletteItemKind::Action(PaletteAction::TogglePlanMode)
        )));
    }

    #[test]
    fn ascii_case_insensitive_search_and_subsequence_scoring_work() {
        assert_eq!(
            find_ascii_case_insensitive("Fix Postgres Timeout", "postgres"),
            Some(4)
        );
        assert_eq!(
            find_ascii_case_insensitive("中文 POSTGRES", "postgres"),
            Some(7)
        );
        assert_eq!(fuzzy_score_lower("New Task", "new task"), Some(100));
        assert_eq!(fuzzy_score_lower("New Task", "ntk"), Some(30));
        assert_eq!(fuzzy_score_lower("测试会话", "会话"), Some(60));
    }

    #[test]
    fn command_palette_matches_slash_commands_prompts_and_skills() {
        let groups = Vec::new();
        let map = HashMap::new();
        let prompts = vec![cnx_runtime::CustomPromptTemplate {
            name: "audit-sql".into(),
            description: "Audit SQL migrations".into(),
            description_zh: "审计 SQL 迁移".into(),
            description_en: "Audit SQL migrations".into(),
            body: "Check SQL indexes carefully".into(),
            source: cnx_runtime::workspace_context::ProfileSource::User,
            path: PathBuf::from("/tmp/audit-sql.md"),
        }];
        let reg = cnx_runtime::SkillRegistry::with_builtin_skills();
        let skills = reg.all().to_vec();

        let slash_hits = search_palette_items_extended(
            "/compact",
            false,
            &[],
            &[],
            &groups,
            &map,
            crate::workbench::slash_commands::BUILTIN_SLASH_COMMANDS,
            &prompts,
            &skills,
        );
        assert!(slash_hits.iter().any(|h| matches!(
            &h.kind,
            PaletteItemKind::SlashCommand { cmd } if cmd == "compact"
        )));

        let prompt_hits = search_palette_items_extended(
            "audit-sql",
            false,
            &[],
            &[],
            &groups,
            &map,
            crate::workbench::slash_commands::BUILTIN_SLASH_COMMANDS,
            &prompts,
            &skills,
        );
        assert!(prompt_hits.iter().any(|h| matches!(
            &h.kind,
            PaletteItemKind::Prompt { name } if name == "audit-sql"
        )));

        if let Some(first_skill) = skills.first() {
            let skill_hits = search_palette_items_extended(
                &format!("${}", first_skill.id),
                false,
                &[],
                &[],
                &groups,
                &map,
                crate::workbench::slash_commands::BUILTIN_SLASH_COMMANDS,
                &prompts,
                &skills,
            );
            assert!(skill_hits.iter().any(|h| matches!(
                &h.kind,
                PaletteItemKind::Skill { id } if id == &first_skill.id
            )));
        }
    }

    #[test]
    fn non_ascii_snippet_handles_unicode_expansion_and_partial_top_24() {
        let mut s = Session::new("s-uni", "Other");
        // Turkish capital 'İ' expands in byte length when lowercased ("i\u{307}").
        s.messages.push(cnx_runtime::Message::user(
            "İİİİ prefix before 中文关键词 suffix",
        ));
        let excerpt = first_matching_snippet(&s, "中文").expect("unicode snippet");
        assert!(excerpt.contains("中文关键词"), "got: {excerpt:?}");

        let branches: Vec<String> = (0..40).map(|i| format!("feat/item-{i:02}")).collect();
        let hits = search_palette_items("feat/item", false, &[], &branches, &[], &HashMap::new());
        assert_eq!(hits.len(), 24);
        assert_eq!(hits[0].title, "Checkout: feat/item-00");
    }

    #[test]
    fn palette_finds_clone_action_and_surfaces_pasted_github_url_first() {
        let zh_hits = search_palette_items("克隆", true, &[], &[], &[], &HashMap::new());
        assert!(zh_hits.iter().any(|item| matches!(
            item.kind,
            PaletteItemKind::Action(PaletteAction::CloneGitHubRepo)
        )));

        let en_hits = search_palette_items("clone", false, &[], &[], &[], &HashMap::new());
        assert!(en_hits.iter().any(|item| matches!(
            item.kind,
            PaletteItemKind::Action(PaletteAction::CloneGitHubRepo)
        )));

        let url_hits = search_palette_items(
            "https://github.com/rust-lang/rust",
            false,
            &[],
            &[],
            &[],
            &HashMap::new(),
        );
        assert_eq!(
            url_hits.first().map(|item| &item.kind),
            Some(&PaletteItemKind::CloneGitHub {
                url: "https://github.com/rust-lang/rust.git".into()
            })
        );
    }
}
