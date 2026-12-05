use crate::projects;
use pi_agent_core::Session;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteAction {
    NewTask,
    NewWorktree,
    TogglePlanMode,
    ToggleReview,
    ToggleTerminal,
    OpenSettings,
    CompactSession,
    PopoutDiff,
    PopoutThread,
    OpenInIde,
    OpenInNewWindow,
    SetSandbox(pi_agent_core::SandboxMode),
    SetReasoning(pi_agent_core::ReasoningEffort),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteItemKind {
    Action(PaletteAction),
    Model { key: String },
    Branch { name: String },
    Thread { root: PathBuf, session_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub badge: String,
    pub kind: PaletteItemKind,
}

fn fuzzy_score(haystack: &str, query: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let h = haystack.to_lowercase();
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    if h == q {
        return Some(100);
    }
    if h.starts_with(&q) {
        return Some(80);
    }
    if h.contains(&q) {
        return Some(60);
    }
    let mut qi = q.chars();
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

fn first_matching_snippet(session: &Session, query_lower: &str) -> Option<String> {
    for msg in session.messages.iter().rev() {
        let lower = msg.content.to_lowercase();
        if let Some(pos) = lower.find(query_lower) {
            let start_byte = msg
                .content
                .char_indices()
                .map(|(i, _)| i)
                .rfind(|&i| i <= pos.saturating_sub(24))
                .unwrap_or(0);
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
            subtitle: "/new · ⌘N".into(),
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
            subtitle: "/plan · ⌘⇧P".into(),
            badge: tr("模式", "Mode").into(),
            kind: PaletteItemKind::Action(PaletteAction::TogglePlanMode),
        },
        PaletteItem {
            id: "act-review".into(),
            title: tr("打开/关闭 Diff 审查面板", "Toggle Diff Review Panel").into(),
            subtitle: "/review · ⌘⇧D".into(),
            badge: tr("面板", "Panel").into(),
            kind: PaletteItemKind::Action(PaletteAction::ToggleReview),
        },
        PaletteItem {
            id: "act-term".into(),
            title: tr("打开/关闭 PTY 终端抽屉", "Toggle PTY Terminal Drawer").into(),
            subtitle: "⌘J".into(),
            badge: tr("终端", "Terminal").into(),
            kind: PaletteItemKind::Action(PaletteAction::ToggleTerminal),
        },
        PaletteItem {
            id: "act-compact".into(),
            title: tr("压缩当前对话上下文 (/compact)", "Compact Context (/compact)").into(),
            subtitle: tr("释放上下文窗口并降低费用", "Free context window tokens").into(),
            badge: tr("会话", "Session").into(),
            kind: PaletteItemKind::Action(PaletteAction::CompactSession),
        },
        PaletteItem {
            id: "act-popout-diff".into(),
            title: tr("弹出独立 Diff 审查窗口", "Pop out Diff Window").into(),
            subtitle: tr("适合双屏对比代码修改", "Open workspace diff in a separate window").into(),
            badge: tr("窗口", "Window").into(),
            kind: PaletteItemKind::Action(PaletteAction::PopoutDiff),
        },
        PaletteItem {
            id: "act-popout-thread".into(),
            title: tr("弹出独立对话记录窗口", "Pop out Thread Transcript").into(),
            subtitle: tr("在新窗口独立查看当前会话", "View active thread in a standalone window").into(),
            badge: tr("窗口", "Window").into(),
            kind: PaletteItemKind::Action(PaletteAction::PopoutThread),
        },
        PaletteItem {
            id: "act-ide".into(),
            title: tr("在访达 / IDE 中打开当前目录", "Reveal / Open Workspace Externally").into(),
            subtitle: tr("支持 Cursor / VS Code / Zed / Finder", "Cursor / VS Code / Zed / Finder").into(),
            badge: tr("外部", "External").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenInIde),
        },
        PaletteItem {
            id: "act-new-window".into(),
            title: tr("在新窗口打开当前工作区", "Open Workspace in New Window").into(),
            subtitle: tr("启动独立多窗口实例 (--new-window)", "Launch independent desktop window (--new-window)").into(),
            badge: tr("窗口", "Window").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenInNewWindow),
        },
        PaletteItem {
            id: "act-settings".into(),
            title: tr("打开设置", "Open Settings").into(),
            subtitle: "/settings · ⌘,".into(),
            badge: tr("系统", "App").into(),
            kind: PaletteItemKind::Action(PaletteAction::OpenSettings),
        },
    ];

    for mode in pi_agent_core::SandboxMode::ALL {
        let lbl = if is_zh { mode.label_zh() } else { mode.label_en() };
        items.push(PaletteItem {
            id: format!("act-sandbox-{mode:?}"),
            title: format!("{} {lbl}", tr("切换沙箱:", "Sandbox:")),
            subtitle: tr("OS 级文件与网络策略", "OS-level execution sandbox").into(),
            badge: tr("沙箱", "Sandbox").into(),
            kind: PaletteItemKind::Action(PaletteAction::SetSandbox(mode)),
        });
    }

    for effort in pi_agent_core::ReasoningEffort::ALL {
        let lbl = if is_zh { effort.label_zh() } else { effort.label_en() };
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

pub fn search_palette_items(
    query: &str,
    is_zh: bool,
    models: &[(String, String)],
    branches: &[String],
    project_groups: &[projects::ProjectTreeGroup],
    loaded_sessions: &HashMap<PathBuf, Vec<&Session>>,
) -> Vec<PaletteItem> {
    let q = query.trim();
    let q_lower = q.to_lowercase();
    let mut scored: Vec<(i32, PaletteItem)> = Vec::new();

    for item in builtin_palette_actions(is_zh) {
        let score = fuzzy_score(&format!("{} {}", item.title, item.subtitle), q);
        if let Some(s) = score {
            scored.push((s + 10, item));
        }
    }

    for (key, label) in models {
        if let Some(s) = fuzzy_score(label, q) {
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
        if let Some(s) = fuzzy_score(branch, q) {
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
                let title_score = fuzzy_score(&session.title, q);
                let snippet = if q_lower.len() >= 2 {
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
                if let Some(s) = fuzzy_score(&format!("{} {}", thread.title, group.name), q) {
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

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
    scored.into_iter().take(24).map(|(_, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_palette_matches_actions_and_cross_project_message_text() {
        let root_a = PathBuf::from("/proj/alpha");
        let mut s = Session::new("s1", "API Refactor");
        s.messages
            .push(pi_agent_core::Message::user("Fix postgres pool timeout"));
        let mut map = HashMap::new();
        map.insert(root_a.clone(), vec![&s]);

        let groups = vec![projects::ProjectTreeGroup {
            root: root_a.clone(),
            name: "alpha".into(),
            is_active: true,
            exists_on_disk: true,
            threads: Vec::new(),
        }];

        let hits = search_palette_items(
            "postgres",
            false,
            &[],
            &[],
            &groups,
            &map,
        );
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
}
