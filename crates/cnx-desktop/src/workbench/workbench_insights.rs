//! Deep Pure-Rust + GPUI Expansion for Primary Full-Screen Workbenches (Zero WebView):
//! - W1: History & Multi-Session Intelligence Workbench (`selected_nav == "history"`)
//! - W2: Activity Center Operational Command Strip (`selected_nav == "activity"`)
//! - W3: Code Review 4th Tab — Architecture Blast-Radius, Public API Delta & Test Coverage (`right_tab == 3`)
//! - W4: Automations Engineering Hub — Reliability Telemetry, Audit CSV Export & 1-Click Recipes
//! - W5: Skills, Plugins & MCP Ecosystem — Workspace Tech-Stack Recommender & 0-Process Lazy Cache Bar

use super::*;
use crate::ui_primitives::heading;
use github::GhPrSummary;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileArchitectureHotspot {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
    pub public_api_deltas: usize,
    pub is_test: bool,
    pub risk_level: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiffArchitectureReport {
    pub total_additions: usize,
    pub total_deletions: usize,
    pub prod_files_changed: usize,
    pub test_files_changed: usize,
    pub total_public_api_deltas: usize,
    pub hotspots: Vec<FileArchitectureHotspot>,
}

fn line_touches_public_api(trimmed: &str) -> bool {
    trimmed.starts_with("pub fn ")
        || trimmed.starts_with("pub async fn ")
        || trimmed.starts_with("pub struct ")
        || trimmed.starts_with("pub enum ")
        || trimmed.starts_with("pub trait ")
        || trimmed.starts_with("pub type ")
        || trimmed.starts_with("export function ")
        || trimmed.starts_with("export async function ")
        || trimmed.starts_with("export class ")
        || trimmed.starts_with("export interface ")
        || trimmed.starts_with("export type ")
        || trimmed.starts_with("func ")
}

/// Pure-Rust static diff architecture & blast-radius analyzer across `(path, unified_patch)` pairs.
pub(crate) fn compute_diff_architecture_hotspots(
    diff_files: &[(String, String)],
) -> DiffArchitectureReport {
    let mut total_additions = 0usize;
    let mut total_deletions = 0usize;
    let mut prod_files_changed = 0usize;
    let mut test_files_changed = 0usize;
    let mut total_public_api_deltas = 0usize;
    let mut hotspots = Vec::with_capacity(diff_files.len());

    for (path, patch) in diff_files {
        let is_test = review::is_test_file_path(path);
        if is_test {
            test_files_changed += 1;
        } else {
            prod_files_changed += 1;
        }
        let mut add = 0usize;
        let mut del = 0usize;
        let mut api_deltas = 0usize;
        for raw in patch.lines() {
            if raw.starts_with("+++") || raw.starts_with("---") || raw.starts_with("@@") {
                continue;
            }
            if let Some(rest) = raw.strip_prefix('+') {
                add += 1;
                if !is_test && line_touches_public_api(rest.trim_start()) {
                    api_deltas += 1;
                }
            } else if let Some(rest) = raw.strip_prefix('-') {
                del += 1;
                if !is_test && line_touches_public_api(rest.trim_start()) {
                    api_deltas += 1;
                }
            }
        }
        total_additions += add;
        total_deletions += del;
        total_public_api_deltas += api_deltas;
        let churn = add + del;
        let risk_level = if !is_test && (api_deltas >= 3 || churn >= 180) {
            "HIGH"
        } else if !is_test && (api_deltas >= 1 || churn >= 60) {
            "MEDIUM"
        } else {
            "LOW"
        };
        hotspots.push(FileArchitectureHotspot {
            path: path.clone(),
            additions: add,
            deletions: del,
            public_api_deltas: api_deltas,
            is_test,
            risk_level,
        });
    }

    hotspots.sort_by(|a, b| {
        (b.public_api_deltas * 40 + b.additions + b.deletions)
            .cmp(&(a.public_api_deltas * 40 + a.additions + a.deletions))
            .then_with(|| a.path.cmp(&b.path))
    });

    DiffArchitectureReport {
        total_additions,
        total_deletions,
        prod_files_changed,
        test_files_changed,
        total_public_api_deltas,
        hotspots,
    }
}

/// Detects active workspace language & tooling markers in pure Rust without external processes.
pub(crate) fn detect_workspace_tech_stacks(
    ws: &Path,
) -> Vec<(&'static str, &'static [&'static str])> {
    let probes: &[(&str, &str, &[&str])] = &[
        (
            "Cargo.toml",
            "Rust / Cargo",
            &["rust", "cargo", "clippy", "gpui"],
        ),
        (
            "package.json",
            "Node / TypeScript",
            &["ts", "typescript", "react", "node", "web"],
        ),
        (
            "pyproject.toml",
            "Python",
            &["python", "pytest", "uv", "data"],
        ),
        ("go.mod", "Go", &["go", "golang"]),
        (
            "Dockerfile",
            "Docker / Container",
            &["docker", "container", "deploy"],
        ),
        (
            ".github/workflows",
            "GitHub Actions CI",
            &["ci", "github", "workflow", "pr"],
        ),
    ];
    let mut detected = Vec::new();
    for &(marker, label, keywords) in probes {
        if ws.join(marker).exists() {
            detected.push((label, keywords));
        }
    }
    detected
}

pub(crate) fn is_readonly_safe_tool_name(name: &str) -> bool {
    matches!(
        name,
        "read_file"
            | "view_file"
            | "grep"
            | "grep_search"
            | "find"
            | "list_dir"
            | "web_search"
            | "lsp_definition"
            | "lsp_references"
            | "lsp_hover"
            | "lsp_symbols"
            | "semantic_search"
    )
}

struct BuiltinAutomationRecipe {
    id: &'static str,
    title_zh: &'static str,
    title_en: &'static str,
    cron_desc: &'static str,
    prompt_zh: &'static str,
    prompt_en: &'static str,
}

const BUILTIN_AUTOMATION_RECIPES: &[BuiltinAutomationRecipe] = &[
    BuiltinAutomationRecipe {
        id: "sec-sweep",
        title_zh: "夜间 Diff 安全与密钥巡检",
        title_en: "Nightly Security & Secret Sweep",
        cron_desc: "0 2 * * *",
        prompt_zh: "审计最近的提交与工作区配置，排查硬编码凭据、绕过 TLS 校验、不安全的 shell 拼接以及过宽的 CI 工作流权限，并汇总可行的修复建议。",
        prompt_en: "Audit recent commits and workspace configs for hardcoded credentials, TLS bypasses, unsafe shell interpolation, or overly broad CI workflow permissions, and summarize actionable fixes.",
    },
    BuiltinAutomationRecipe {
        id: "ci-triage",
        title_zh: "晨间失败 CI 与待审 PR 汇总",
        title_en: "Morning PR & Failing-CI Digest",
        cron_desc: "30 8 * * 1-5",
        prompt_zh: "检查本仓库中未关闭的 Pull Request 与最近的 CI 运行，指出失败的检查项并给出根因推测，列出被阻塞的评审讨论。",
        prompt_en: "Inspect open pull requests and recent CI runs in this repository, highlight failing checks with root-cause hypotheses, and list blocked review threads.",
    },
    BuiltinAutomationRecipe {
        id: "hygiene-sweep",
        title_zh: "孤立死代码与编译告警清理",
        title_en: "Dead-Code & Compiler Warning Sweep",
        cron_desc: "0 18 * * 5",
        prompt_zh: "在整个工作区运行非破坏性的静态检查，找出未使用的辅助函数、过期的特性开关与编译告警，并在独立工作树中准备最小化的清理补丁。",
        prompt_en: "Run non-destructive static checks across the workspace to identify unused helpers, stale feature flags, or compiler lints, and prepare a minimal cleanup patch in an isolated worktree.",
    },
    BuiltinAutomationRecipe {
        id: "test-gap",
        title_zh: "核心变更单测缺口补齐",
        title_en: "Untested Diff Coverage Guard",
        cron_desc: "0 20 * * 1-5",
        prompt_zh: "对比最近的生产代码改动与单元测试更新，找出未覆盖的边界情况，并在独立工作树中补充确定性的单元测试。",
        prompt_en: "Compare recent production code changes against unit test updates, pinpoint uncovered edge cases, and add deterministic unit tests in an isolated worktree.",
    },
];

impl PiDesktopApp {
    // ── W1: Deep History & Multi-Session Intelligence Workbench ─────────────

    pub(super) fn render_deep_history_workbench(
        &self,
        _window: &mut Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let filter = self.aux_ui.history_workbench_filter;
        let active_convs: Vec<_> = self
            .conversations
            .iter()
            .filter(|e| {
                !self
                    .session_summaries
                    .get(&e.id)
                    .is_some_and(|s| s.archived)
            })
            .collect();
        let total_cnt = active_convs.len();
        let pinned_cnt = active_convs
            .iter()
            .filter(|e| self.session_summaries.get(&e.id).is_some_and(|s| s.pinned))
            .count();
        let wt_cnt = active_convs
            .iter()
            .filter(|e| {
                self.session_summaries
                    .get(&e.id)
                    .is_some_and(|s| s.has_worktree)
            })
            .count();
        let running_cnt = self.active_runs.len();
        let forked_cnt = active_convs
            .iter()
            .filter(|e| {
                self.session_ref(&e.id)
                    .and_then(|s| s.parent_session_id.as_ref())
                    .is_some()
            })
            .count();
        let empty_draft_ids: Vec<String> = active_convs
            .iter()
            .filter(|e| {
                let sum = self.session_summaries.get(&e.id);
                e.id != self.session.id
                    && !sum.is_some_and(|s| s.pinned || s.has_worktree)
                    && sum.is_some_and(|s| s.message_count == 0)
                    && !self.is_session_executing(&e.id)
            })
            .map(|e| e.id.clone())
            .collect();

        let filtered: Vec<_> = active_convs
            .into_iter()
            .filter(|e| {
                let sum = self.session_summaries.get(&e.id);
                match filter {
                    1 => sum.is_some_and(|s| s.pinned),
                    2 => sum.is_some_and(|s| s.has_worktree),
                    3 => self
                        .session_ref(&e.id)
                        .and_then(|s| s.parent_session_id.as_ref())
                        .is_some(),
                    4 => self.is_session_executing(&e.id),
                    _ => true,
                }
            })
            .collect();

        let pills: [(u8, String); 5] = [
            (
                0,
                format!("{} ({total_cnt})", if is_zh { "全部" } else { "All" }),
            ),
            (
                1,
                format!("{} ({pinned_cnt})", if is_zh { "已置顶" } else { "Pinned" }),
            ),
            (2, format!("Worktrees ({wt_cnt})")),
            (
                3,
                format!(
                    "{} ({forked_cnt})",
                    if is_zh { "分叉线程" } else { "Forked" }
                ),
            ),
            (
                4,
                format!(
                    "{} ({running_cnt})",
                    if is_zh { "运行中" } else { "Running" }
                ),
            ),
        ];

        div()
            .id("compact-history-list")
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_y_scroll()
            .p_5()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(heading(self.t().conversation_history))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(if is_zh {
                                        "多会话线程总览：支持按置顶、Worktree 隔离、分叉谱系与运行态筛选，一键分叉至独立 Worktree 或复制记录。"
                                    } else {
                                        "Multi-session thread hub: filter by Pinned, Worktrees, Forked lineage, or Running status, and fork directly into isolated worktrees."
                                    }),
                            ),
                    )
                    .when(!empty_draft_ids.is_empty(), |hdr| {
                        let prune_cnt = empty_draft_ids.len();
                        hdr.child(
                            Button::new("history-prune-empty-btn")
                                .ghost()
                                .xsmall()
                                .child(if is_zh {
                                    format!("归档空草稿 ({prune_cnt})")
                                } else {
                                    format!("Archive Empty ({prune_cnt})")
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    for sid in &empty_draft_ids {
                                        this.delete_conversation(sid, window, cx);
                                    }
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .children(pills.into_iter().map(|(code, lbl)| {
                        Button::new(("hist-wb-filter", code as usize))
                            .ghost()
                            .xsmall()
                            .selected(filter == code)
                            .child(lbl)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.aux_ui.history_workbench_filter = code;
                                cx.notify();
                            }))
                    })),
            )
            .children(filtered.into_iter().enumerate().map(|(idx, entry)| {
                let id_open = entry.id.clone();
                let id_fork_wt = entry.id.clone();
                let id_copy = entry.id.clone();
                let is_curr = entry.id == self.session.id;
                let running = self.is_session_executing(&entry.id);
                let sum_opt = self.session_summaries.get(&entry.id);
                let is_pinned = sum_opt.is_some_and(|s| s.pinned);
                let msg_cnt = sum_opt.map(|s| s.message_count).unwrap_or(0);
                let has_changes = sum_opt.is_some_and(|s| s.has_changes);
                let has_wt = sum_opt.is_some_and(|s| s.has_worktree);
                let branch_badge = sum_opt.and_then(|s| s.worktree_branch.clone());
                div()
                    .id(("hist-wb-row", idx))
                    .p_3()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(if is_curr {
                        rgb(c.link)
                    } else {
                        rgba(c.card_border)
                    })
                    .bg(rgb(c.card_bg))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .id(("hist-wb-open", idx))
                            .min_w_0()
                            .flex_1()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.sidebar.selected_nav = "chat";
                                this.activate_conversation(&id_open, window, cx);
                            }))
                            .v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(self.ui_text(13.))
                                            .font_semibold()
                                            .text_color(rgb(c.text_primary))
                                            .truncate()
                                            .child(entry.title.clone()),
                                    )
                                    .when(is_pinned, |r| {
                                        r.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(rgb(c.link))
                                                .child("★"),
                                        )
                                    })
                                    .when(running, |r| {
                                        r.child(
                                            div()
                                                .px_1p5()
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgb(c.accent_green))
                                                .child(self.tr("运行中", "Running")),
                                        )
                                    })
                                    .when_some(branch_badge, |r, br| {
                                        r.child(
                                            div()
                                                .px_1p5()
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(format!("⎇ {br}")),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!(
                                        "{} msgs{}{}",
                                        msg_cnt,
                                        if has_changes { " · Δ files" } else { "" },
                                        if has_wt { " · worktree" } else { "" }
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new(("hist-wb-fork-wt", idx))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("分叉 Worktree", "Fork WT"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.sidebar.selected_nav = "chat";
                                        this.fork_conversation_into_worktree(
                                            &id_fork_wt, window, cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(("hist-wb-copy-md", idx))
                                    .ghost()
                                    .xsmall()
                                    .child("MD")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = this.ensure_session_loaded(&id_copy);
                                        if let Some(sess) = this.session_ref(&id_copy) {
                                            let mut md = format!("# {}\n\n", sess.title);
                                            for m in &sess.messages {
                                                if m.role == cnx_runtime::Role::System {
                                                    continue;
                                                }
                                                md.push_str(&format!(
                                                    "## {:?}\n{}\n\n",
                                                    m.role, m.content
                                                ));
                                            }
                                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                md,
                                            ));
                                            this.status_message = this
                                                .tr(
                                                    "已复制会话 Markdown 到剪贴板",
                                                    "Copied session Markdown to clipboard",
                                                )
                                                .into();
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
            }))
            .into_any_element()
    }

    // ── W2: Activity Center Operational Command Strip ───────────────────────

    pub(super) fn render_activity_command_center_strip(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let ro_approval_sids: Vec<String> = self
            .active_runs
            .iter()
            .filter_map(|(sid, run)| {
                let ap = run.pending_approval.as_ref()?;
                is_readonly_safe_tool_name(&ap.call.name).then(|| sid.clone())
            })
            .collect();
        let unread_total = self.unread_completed_sessions.len()
            + self.activity.activity_unread
            + self
                .auto_state
                .automation_inbox
                .iter()
                .filter(|i| !i.archived && i.unread)
                .count();
        let today = desktop_state::today_utc_date();
        let (today_tokens, today_usd) = self
            .aux_ui
            .usage_ledger
            .iter()
            .filter(|e| e.date == today)
            .fold((0u64, 0.0f64), |(tok, usd), e| {
                (
                    tok.saturating_add(e.input_tokens)
                        .saturating_add(e.output_tokens),
                    usd + e.cost_usd,
                )
            });

        div()
            .id("activity-command-center-strip")
            .p_3()
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.card_bg))
            .h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .font_features(crate::theme::tabular_nums())
                    .text_color(rgb(c.text_primary))
                    .child(crate::brand_icons::vector_micro_icon(
                        crate::brand_icons::VectorMicroGlyph::Bolt,
                        12.,
                        c.link,
                    ))
                    .child(format!(
                        "{}: {}  ·  {}: {}  ·  {}: {} tok (${today_usd:.4})",
                        if is_zh { "活跃并发" } else { "Active Runs" },
                        self.active_runs.len(),
                        if is_zh { "未读项" } else { "Unread" },
                        unread_total,
                        if is_zh { "今日消耗" } else { "Today" },
                        today_tokens,
                    )),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .when(!ro_approval_sids.is_empty(), |row| {
                        let cnt = ro_approval_sids.len();
                        row.child(
                            Button::new("activity-batch-approve-readonly")
                                .primary()
                                .xsmall()
                                .child(if is_zh {
                                    format!("一键放行只读工具 ({cnt})")
                                } else {
                                    format!("Approve Read-Only ({cnt})")
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    for sid in &ro_approval_sids {
                                        this.resolve_tool_approval(
                                            sid,
                                            cnx_runtime::ToolApprovalDecision::AllowOnce,
                                            cx,
                                        );
                                    }
                                })),
                        )
                    })
                    .when(unread_total > 0, |row| {
                        row.child(
                            Button::new("activity-mark-all-read-btn")
                                .secondary()
                                .xsmall()
                                .child(self.tr("全部标为已读", "Mark All Read"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.unread_completed_sessions.clear();
                                    this.activity.activity_unread = 0;
                                    for item in &mut this.auto_state.automation_inbox {
                                        item.unread = false;
                                    }
                                    this.persist_active_session();
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    // ── W3: Code Review 4th Tab — Architecture & Complexity Hotspots ────────

    pub(super) fn render_code_review_hotspots_tab(
        &self,
        pr: &GhPrSummary,
        diff_files: &[(String, String)],
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let rep = compute_diff_architecture_hotspots(diff_files);
        let max_churn = rep
            .hotspots
            .iter()
            .map(|h| h.additions + h.deletions)
            .max()
            .unwrap_or(1)
            .max(1);
        let missing_tests = rep.prod_files_changed > 0 && rep.test_files_changed == 0;
        let pr_num = pr.number;
        let pr_title = pr.title.clone();
        let top_prod_paths: Vec<String> = rep
            .hotspots
            .iter()
            .filter(|h| !h.is_test)
            .take(8)
            .map(|h| format!("`{}` (+{}/-{})", h.path, h.additions, h.deletions))
            .collect();

        div()
            .id("cr-hotspots-tab-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_4()
            .v_flex()
            .gap_3()
            .child(
                div()
                    .p_3()
                    .rounded(px(8.))
                    .bg(colors.panel_surface)
                    .border_1()
                    .border_color(colors.border_subtle)
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(self.ui_px(13.))
                                    .font_semibold()
                                    .text_color(colors.text)
                                    .child(if is_zh {
                                        format!(
                                            "爆炸半径与接口面分析：+{} / -{} 行 · 生产文件 {} · 测试文件 {} · 公开 API 变更 {}",
                                            rep.total_additions,
                                            rep.total_deletions,
                                            rep.prod_files_changed,
                                            rep.test_files_changed,
                                            rep.total_public_api_deltas
                                        )
                                    } else {
                                        format!(
                                            "Blast Radius & API Surface: +{} / -{} · {} prod / {} test files · {} public API delta(s)",
                                            rep.total_additions,
                                            rep.total_deletions,
                                            rep.prod_files_changed,
                                            rep.test_files_changed,
                                            rep.total_public_api_deltas
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_px(11.5))
                                    .text_color(if missing_tests {
                                        colors.warning_text
                                    } else {
                                        colors.success_text
                                    })
                                    .child(if missing_tests {
                                        if is_zh {
                                            "⚠ 测试覆盖信号：本次变更修改了生产代码但未包含任何单测文件。"
                                        } else {
                                            "⚠ Test Coverage Signal: production files were modified with 0 test files in this PR."
                                        }
                                    } else if is_zh {
                                        "✓ 测试覆盖信号：变更集已同步包含单测或集成测试更新。"
                                    } else {
                                        "✓ Test Coverage Signal: test files accompany production changes."
                                    }),
                            ),
                    )
                    .when(rep.prod_files_changed > 0, |hdr| {
                        hdr.child(
                            Button::new("cr-hotspots-gen-tests-ai")
                                .primary()
                                .xsmall()
                                .child(if is_zh {
                                    "让 AI 补齐缺失单测"
                                } else {
                                    "Generate Tests with AI"
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.sidebar.selected_nav = "chat";
                                    let prompt = format!(
                                        "Design and add deterministic unit tests covering the high-churn / public-API changes in #{pr_num} ({pr_title}): {}",
                                        top_prod_paths.join(", ")
                                    );
                                    this.prefill_composer_draft(prompt, window, cx);
                                })),
                        )
                    }),
            )
            .children(rep.hotspots.into_iter().enumerate().map(|(h_idx, hs)| {
                let churn = hs.additions + hs.deletions;
                let bar_w = ((churn as f32 / max_churn as f32) * 140.0).clamp(6.0, 140.0);
                let (risk_bg, risk_fg) = match hs.risk_level {
                    "HIGH" => (colors.danger_surface, colors.danger_text),
                    "MEDIUM" => (colors.warning_surface, colors.warning_text),
                    _ => (colors.active_row, colors.text_muted),
                };
                let jump_path = hs.path.clone();
                div()
                    .id(("cr-hotspot-row", h_idx))
                    .p_2p5()
                    .rounded(px(8.))
                    .bg(colors.panel_surface)
                    .border_1()
                    .border_color(colors.border_subtle)
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .v_flex()
                            .gap(px(3.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .bg(risk_bg)
                                            .text_size(self.ui_px(10.))
                                            .font_semibold()
                                            .text_color(risk_fg)
                                            .child(if hs.is_test { "TEST" } else { hs.risk_level }),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_px(12.))
                                            .font_medium()
                                            .text_color(colors.text)
                                            .truncate()
                                            .child(hs.path),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .text_size(self.ui_px(11.))
                                    .text_color(colors.text_muted)
                                    .child(format!("+{} / -{}", hs.additions, hs.deletions))
                                    .when(hs.public_api_deltas > 0, |r| {
                                        r.child(format!("· {} pub API", hs.public_api_deltas))
                                    })
                                    .child(
                                        div()
                                            .w(px(bar_w))
                                            .h(px(5.))
                                            .rounded(px(2.5))
                                            .bg(colors.link),
                                    ),
                            ),
                    )
                    .child(
                        Button::new(("cr-hotspot-open", h_idx))
                            .ghost()
                            .xsmall()
                            .child(if is_zh { "查看 Diff" } else { "Inspect" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.gh.active_pr_diff_selected = Some(jump_path.clone());
                                this.gh.code_review_right_tab = 1;
                                cx.notify();
                            })),
                    )
            }))
            .into_any_element()
    }

    // ── W4: Automations Engineering Hub & 1-Click Recipe Gallery ────────────

    pub(super) fn render_automations_engineering_hub(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let total_rules = self.auto_state.automations.len();
        let wt_isolated = self
            .auto_state
            .automations
            .iter()
            .filter(|a| a.use_worktree)
            .count();
        let total_runs = self.auto_state.automation_runs.len();
        let ok_runs = self
            .auto_state
            .automation_runs
            .iter()
            .filter(|r| {
                let s = r.status.to_ascii_lowercase();
                s.contains("ok") || s.contains("complete") || s.contains("success")
            })
            .count();
        let telemetry_summary = format_automation_telemetry_summary(
            wt_isolated,
            total_rules,
            ok_runs,
            total_runs,
            is_zh,
        );

        div()
            .v_flex()
            .gap_2p5()
            .child(
                div()
                    .p_3()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.card_bg))
                    .v_flex()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(c.text_primary))
                                    .child(telemetry_summary),
                            )
                            .when(total_runs > 0, |row| {
                                row.child(
                                    Button::new("auto-export-audit-csv")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("复制运行审计 CSV", "Copy Audit CSV"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let mut csv = String::from(
                                                "run_id,automation,status,duration_s,input_tokens,output_tokens,cost_usd\n",
                                            );
                                            for r in &this.auto_state.automation_runs {
                                                csv.push_str(&format!(
                                                    "{},\"{}\",{},{},{},{},{}\n",
                                                    r.id,
                                                    r.automation_name.replace('"', "'"),
                                                    r.status,
                                                    r.duration_secs,
                                                    r.input_tokens,
                                                    r.output_tokens,
                                                    r.cost_usd
                                                ));
                                            }
                                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                csv,
                                            ));
                                            this.status_message = this
                                                .tr(
                                                    "已复制自动化运行审计 CSV",
                                                    "Copied automation audit CSV",
                                                )
                                                .into();
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("一键工程模板:", "1-Click Recipes:")),
                            )
                            .children(BUILTIN_AUTOMATION_RECIPES.iter().map(|rec| {
                                let title = if is_zh { rec.title_zh } else { rec.title_en };
                                let cron_expr = rec.cron_desc;
                                let prompt_txt = if is_zh { rec.prompt_zh } else { rec.prompt_en };
                                Button::new(SharedString::from(format!("auto-recipe-{}", rec.id)))
                                    .secondary()
                                    .xsmall()
                                    .tooltip(format!("Cron `{cron_expr}` · {prompt_txt}"))
                                    .child(title)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.auto_state.automations_tab = 0;
                                        this.auto_state.automation_form = true;
                                        this.auto_state.automation_use_worktree = true;
                                        if let Some(ref inputs) = this.auto_state.inputs {
                                            let name_str = title.to_string();
                                            let p_str = prompt_txt.to_string();
                                            let c_str = cron_expr.to_string();
                                            inputs.automation_name.update(cx, |i, cx| {
                                                i.set_value(name_str, window, cx)
                                            });
                                            inputs.automation_prompt.update(cx, |i, cx| {
                                                i.set_value(p_str, window, cx)
                                            });
                                            inputs.automation_cron_input.update(cx, |i, cx| {
                                                i.set_value(c_str, window, cx)
                                            });
                                        }
                                        cx.notify();
                                    }))
                            })),
                    ),
            )
            .into_any_element()
    }

    // ── W5: Skills, Plugins & MCP Workspace Recommender + Lazy-Cache Bar ────

    pub(super) fn render_skills_workspace_recommender_and_mcp_cache(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let ws = self.active_workspace_dir();
        let stacks = detect_workspace_tech_stacks(&ws);
        let mut rec_skills: Vec<(String, String)> = Vec::new();
        for s in self.skill_registry.all() {
            let hay = format!(
                "{} {} {} {}",
                s.id.to_ascii_lowercase(),
                s.name.to_ascii_lowercase(),
                s.name_en.to_ascii_lowercase(),
                s.description_en.to_ascii_lowercase()
            );
            let matched = stacks
                .iter()
                .any(|(_, kws)| kws.iter().any(|kw| hay.contains(kw)));
            if matched && rec_skills.len() < 5 {
                let disp = if is_zh && !s.name.trim().is_empty() {
                    s.name.clone()
                } else if !s.name_en.trim().is_empty() {
                    s.name_en.clone()
                } else {
                    s.id.clone()
                };
                rec_skills.push((s.id.clone(), disp));
            }
        }
        let cached_srv_cnt = self.preferences.mcp_cached_tools.len();
        let cached_tool_cnt: usize = self
            .preferences
            .mcp_cached_tools
            .values()
            .map(Vec::len)
            .sum();
        let enabled_mcp_cnt = self
            .preferences
            .mcp_servers
            .iter()
            .filter(|s| s.enabled)
            .count();

        div()
            .p_3()
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.card_bg))
            .v_flex()
            .gap_2()
            .when(!stacks.is_empty(), |box_col| {
                let stack_labels: Vec<&str> = stacks.iter().map(|(l, _)| *l).collect();
                box_col.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(if is_zh {
                                    format!("当前仓库技术栈识别：{}", stack_labels.join(" · "))
                                } else {
                                    format!("Detected Workspace Stack: {}", stack_labels.join(" · "))
                                }),
                        )
                        .children(rec_skills.into_iter().enumerate().map(|(idx, (sid, disp))| {
                            Button::new(("ws-rec-skill", idx))
                                .secondary()
                                .xsmall()
                                .child(format!("+ {disp}"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let list = this
                                        .draft_state
                                        .draft_skills
                                        .entry(this.session.id.clone())
                                        .or_default();
                                    if !list.iter().any(|x| x == &sid) {
                                        list.push(sid.clone());
                                    }
                                    this.sidebar.selected_nav = "chat";
                                    this.status_message = if this.language == Language::Chinese {
                                        format!("已将推荐技能 `{sid}` 附加到当前对话")
                                    } else {
                                        format!("Attached recommended skill `{sid}` to active thread")
                                    };
                                    cx.notify();
                                }))
                        })),
                )
            })
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(11.5))
                            .font_features(crate::theme::tabular_nums())
                            .text_color(rgba(c.foreground_subtle))
                            .child(crate::brand_icons::vector_micro_icon(
                                crate::brand_icons::VectorMicroGlyph::Bolt,
                                11.5,
                                c.link,
                            ))
                            .child(if is_zh {
                                format!(
                                    "MCP 零进程延迟启动缓存：已缓存 {cached_srv_cnt}/{enabled_mcp_cnt} 个服务（共 {cached_tool_cnt} 个工具 Schema）"
                                )
                            } else {
                                format!(
                                    "MCP 0-Process Lazy Cache: {cached_srv_cnt}/{enabled_mcp_cnt} server(s) cached ({cached_tool_cnt} tool schemas)"
                                )
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .when(enabled_mcp_cnt > 0, |row| {
                                row.child(
                                    Button::new("skills-warm-mcp-cache")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("预热并刷新缓存", "Warm & Refresh Cache"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let enabled: Vec<_> = this
                                                .preferences
                                                .mcp_servers
                                                .iter()
                                                .filter(|s| s.enabled)
                                                .cloned()
                                                .collect();
                                            for srv in enabled {
                                                let mgr = this.mcp_manager.clone();
                                                let sid = srv.id.clone();
                                                let worker = this.runtime.spawn(async move {
                                                    mgr.connect_server(srv).await
                                                });
                                                cx.spawn(async move |this, cx| {
                                                    if let Ok(Ok(tools)) = worker.await {
                                                        let _ = this.update(cx, |this, cx| {
                                                            this.preferences
                                                                .mcp_cached_tools
                                                                .insert(sid, tools);
                                                            this.persist_active_session();
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .detach();
                                            }
                                            this.status_message = this
                                                .tr(
                                                    "正在后台预热并刷新全部启用 MCP 工具缓存…",
                                                    "Warming and refreshing all enabled MCP tool caches…",
                                                )
                                                .into();
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(cached_srv_cnt > 0, |row| {
                                row.child(
                                    Button::new("skills-clear-mcp-cache")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("清空缓存", "Clear Cache"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.preferences.mcp_cached_tools.clear();
                                            this.persist_active_session();
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }
}

pub(crate) fn format_automation_telemetry_summary(
    wt_isolated: usize,
    total_rules: usize,
    ok_runs: usize,
    total_runs: usize,
    is_zh: bool,
) -> String {
    match ok_runs.saturating_mul(100).checked_div(total_runs) {
        None => {
            if is_zh {
                format!(
                    "工程自动化健康度：Worktree 隔离 {wt_isolated}/{total_rules} · 历史运行 0 次（暂无运行记录）"
                )
            } else {
                format!(
                    "Automation Telemetry: {wt_isolated}/{total_rules} worktree-isolated · 0 runs (no run history)"
                )
            }
        }
        Some(rate_pct) => {
            if is_zh {
                format!(
                    "工程自动化健康度：Worktree 隔离 {wt_isolated}/{total_rules} · 历史运行 {total_runs} 次（成功率 {rate_pct}%）"
                )
            } else {
                format!(
                    "Automation Telemetry: {wt_isolated}/{total_rules} worktree-isolated · {total_runs} runs ({rate_pct}% success)"
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        compute_diff_architecture_hotspots, format_automation_telemetry_summary,
        is_readonly_safe_tool_name,
    };

    #[core::prelude::v1::test]
    fn architecture_hotspots_rank_public_api_and_flag_test_coverage() {
        let diff = vec![
            (
                "src/engine.rs".to_string(),
                "@@ -1,2 +1,6 @@\n+pub fn run_pipeline() {}\n+pub struct EngineConfig {}\n+pub enum Mode { A }\n+let x = 1;\n".to_string(),
            ),
            (
                "tests/engine_test.rs".to_string(),
                "@@ -1,1 +1,3 @@\n+#[test]\n+fn smoke() {}\n".to_string(),
            ),
        ];
        let rep = compute_diff_architecture_hotspots(&diff);
        assert_eq!(rep.prod_files_changed, 1);
        assert_eq!(rep.test_files_changed, 1);
        assert_eq!(rep.total_public_api_deltas, 3);
        assert_eq!(rep.hotspots[0].path, "src/engine.rs");
        assert_eq!(rep.hotspots[0].risk_level, "HIGH");
        assert!(is_readonly_safe_tool_name("read_file"));
        assert!(!is_readonly_safe_tool_name("bash"));
    }

    #[core::prelude::v1::test]
    fn automation_telemetry_summary_avoids_misleading_100_percent_when_zero_runs() {
        let zh_zero = format_automation_telemetry_summary(1, 2, 0, 0, true);
        assert!(zh_zero.contains("历史运行 0 次（暂无运行记录）"));
        assert!(!zh_zero.contains("100%"));

        let en_zero = format_automation_telemetry_summary(1, 2, 0, 0, false);
        assert!(en_zero.contains("0 runs (no run history)"));
        assert!(!en_zero.contains("100%"));

        let zh_non_zero = format_automation_telemetry_summary(2, 2, 3, 4, true);
        assert!(zh_non_zero.contains("历史运行 4 次（成功率 75%）"));
    }
}
