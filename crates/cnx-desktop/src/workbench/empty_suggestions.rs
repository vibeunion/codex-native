//! Prominent Empty-State Execution Target Selector (`Local / Worktree / Cloud`)
//! and Live Context-Aware Workspace Cards (Dirty Diff, LSP Problems, Automation Queue, Memories).

use super::*;
use crate::ui_state::DraftExecutionTarget;

impl PiDesktopApp {
    pub(super) fn render_empty_state_target_selector(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        let current = self.project_nav.draft_execution_target;
        let targets = [
            (
                DraftExecutionTarget::Local,
                Glyph::FolderOpen,
                if is_zh { "本地工作区" } else { "Local" },
            ),
            (
                DraftExecutionTarget::Worktree,
                Glyph::GitBranch,
                if is_zh { "隔离 Worktree" } else { "Worktree" },
            ),
            (
                DraftExecutionTarget::Cloud,
                Glyph::Globe,
                if is_zh { "云端沙箱" } else { "Cloud" },
            ),
        ];

        div()
            .id("empty-target-selector")
            .h_flex()
            .items_center()
            .gap_1()
            .p(px(4.))
            .rounded(px(999.))
            .bg(colors.panel_surface)
            .border_1()
            .border_color(colors.border_subtle)
            .children(targets.into_iter().map(|(target, icon, label)| {
                let selected = current == target;
                let id_key = match target {
                    DraftExecutionTarget::Local => "empty-target-local",
                    DraftExecutionTarget::Worktree => "empty-target-worktree",
                    DraftExecutionTarget::Cloud => "empty-target-cloud",
                };
                div()
                    .id(id_key)
                    .cursor_pointer()
                    .px_3()
                    .h(px(28.))
                    .rounded(px(999.))
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .bg(if selected {
                        colors.active_row
                    } else {
                        gpui::transparent_black()
                    })
                    .when(selected, |d| d.border_1().border_color(colors.border))
                    .hover(|s| if selected { s } else { s.bg(colors.hover_row) })
                    .text_size(self.ui_px(12.5))
                    .font_medium()
                    .text_color(if selected {
                        colors.text
                    } else {
                        colors.text_muted
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.project_nav.draft_execution_target = target;
                        cx.notify();
                    }))
                    .child(Icon::new(icon).size(px(13.5)).text_color(if selected {
                        colors.link
                    } else {
                        colors.text_muted
                    }))
                    .child(label)
                    .into_any_element()
            }))
            .into_any_element()
    }

    pub(super) fn render_context_aware_empty_cards(
        &self,
        max_w: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;

        let dirty_files = self.review.files.len();
        let (added_lines, removed_lines) =
            (self.review.total_additions, self.review.total_deletions);

        let diag_count = if !self.ws_ops.problems_diagnostics.is_empty() {
            self.ws_ops.problems_diagnostics.len()
        } else {
            self.ws_ops.lsp_diagnostics.len()
        };

        let unread_inbox = self
            .auto_state
            .automation_inbox
            .iter()
            .filter(|item| item.unread)
            .count();

        let ws_key = self.workspace_dir.to_string_lossy();
        let active_memories: Vec<&cnx_runtime::MemoryItem> = self
            .sync_remote
            .local_memories
            .iter()
            .filter(|m| {
                m.pinned
                    || m.workspace_key
                        .as_deref()
                        .is_some_and(|w| w == ws_key.as_ref())
            })
            .collect();

        let mut cards: Vec<AnyElement> = Vec::new();

        // 1. Live Dirty Diff Card
        if dirty_files > 0 {
            let title = if is_zh {
                format!("{dirty_files} 个未提交变更 (+{added_lines} / -{removed_lines})")
            } else {
                format!("{dirty_files} uncommitted files (+{added_lines} / -{removed_lines})")
            };
            let sub = if is_zh {
                "审查当前工作区改动、生成提交说明或运行回归检查"
            } else {
                "Review working tree diff, draft a commit, or run regression checks"
            };
            cards.push(self.build_empty_context_card(
                "ctx-card-dirty-diff",
                Glyph::GitCompareArrows,
                colors.link,
                title,
                sub.into(),
                if is_zh { "审查改动" } else { "Review Diff" },
                cx,
                |this, window, cx| {
                    this.review_ui.review_visible = true;
                    this.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                    let prompt = if this.language == Language::Chinese {
                        "请审查当前未提交的 Git 变更，指出潜在边界缺陷与可优化项。".to_string()
                    } else {
                        "Review my current uncommitted Git changes and highlight edge cases or improvements.".to_string()
                    };
                    this.prefill_composer_draft(prompt, window, cx);
                },
            ));
        }

        // 2. Live Diagnostics / Problems Card
        if diag_count > 0 {
            let title = if is_zh {
                format!("检测到 {diag_count} 条诊断告警 / 错误")
            } else {
                format!("{diag_count} workspace diagnostics detected")
            };
            let sub = if is_zh {
                "打开 Problems 面板查看详情并填入一键修复草稿"
            } else {
                "Inspect Problems panel and prefill a targeted fix prompt"
            };
            cards.push(self.build_empty_context_card(
                "ctx-card-diagnostics",
                Glyph::CircleAlert,
                colors.warning_text,
                title,
                sub.into(),
                if is_zh { "定位并修复" } else { "Inspect & Fix" },
                cx,
                |this, window, cx| {
                    this.review_ui.review_visible = true;
                    this.overlay_ui.right_panel_tab = RightPanelTab::Problems;
                    let prompt = if this.language == Language::Chinese {
                        "请检查当前工作区的编译器/LSP 诊断错误并给出最小修复。".to_string()
                    } else {
                        "Inspect the active compiler/LSP diagnostics in this workspace and fix them cleanly.".to_string()
                    };
                    this.prefill_composer_draft(prompt, window, cx);
                },
            ));
        }

        // 3. Unread Automation Review Queue Card
        if unread_inbox > 0 {
            let title = if is_zh {
                format!("{unread_inbox} 条自动化运行结果待审阅")
            } else {
                format!("{unread_inbox} automation findings in Review Queue")
            };
            let sub = if is_zh {
                "打开自动化审阅队列查看定时巡检或触发器产出"
            } else {
                "Open Automation Review Queue to triage scheduled run outputs"
            };
            cards.push(self.build_empty_context_card(
                "ctx-card-auto-queue",
                Glyph::Clock3,
                colors.success_text,
                title,
                sub.into(),
                if is_zh {
                    "打开审阅队列"
                } else {
                    "Open Queue"
                },
                cx,
                |this, _window, cx| {
                    this.settings_ui.show_settings = false;
                    this.sidebar.selected_nav = "automations";
                    cx.notify();
                },
            ));
        }

        // 4. Active Workspace Memories Card
        if !active_memories.is_empty() {
            let first_title = active_memories[0].title.clone();
            let count = active_memories.len();
            let title = if is_zh {
                format!("已加载 {count} 条工作区记忆（含「{first_title}」）")
            } else {
                format!("{count} active workspace memories ({first_title})")
            };
            let sub = if is_zh {
                "在右侧 Summary -> Sources 中查看、置顶或编辑记忆条目"
            } else {
                "Inspect, pin, or edit workspace memories in Summary -> Sources"
            };
            cards.push(self.build_empty_context_card(
                "ctx-card-memories",
                Glyph::Sparkles,
                colors.link,
                title,
                sub.into(),
                if is_zh { "管理记忆" } else { "Memories" },
                cx,
                |this, _window, cx| {
                    this.review_ui.review_visible = true;
                    this.overlay_ui.right_panel_tab = RightPanelTab::Summary;
                    this.overlay_ui.summary_section_filter = 2;
                    cx.notify();
                },
            ));
        }

        // Remote PR/MR workbench shortcut only when the workspace actually has
        // a recognizable GitHub/GitLab remote; local changes live in /review.
        if cards.len() < 2 && self.gh.code_review_remote_available {
            cards.push(self.build_empty_context_card(
                "ctx-card-code-review",
                Glyph::GitPullRequest,
                colors.text_muted,
                if is_zh {
                    "处理当前工作区的 PR / MR".into()
                } else {
                    "Triage this workspace's PR / MR".into()
                },
                if is_zh {
                    "查看与当前工作区关联的 GitHub PR / GitLab MR、讨论与差异".into()
                } else {
                    "Inspect GitHub PRs / GitLab MRs tied to this workspace, with diffs and comments"
                        .into()
                },
                if is_zh { "打开 PR / MR" } else { "Open PR / MR" },
                cx,
                |this, window, cx| {
                    this.open_code_review_workbench_action(window, cx);
                },
            ));
        }
        if cards.len() < 2 {
            cards.push(self.build_empty_context_card(
                "ctx-card-arch-overview",
                Glyph::Compass,
                colors.text_muted,
                if is_zh {
                    "梳理架构与关键模块边界".into()
                } else {
                    "Map repository architecture & entrypoints".into()
                },
                if is_zh {
                    "快速扫描仓库目录、构建配置与核心测试入口".into()
                } else {
                    "Summarize crates/modules, build pipeline, and test entrypoints".into()
                },
                if is_zh { "填入提示" } else { "Draft" },
                cx,
                |this, window, cx| {
                    let prompt = if this.language == Language::Chinese {
                        "请梳理当前仓库的整体模块架构、核心数据流与构建测试入口。".to_string()
                    } else {
                        "Map this repository's module architecture, data flow, and build/test entrypoints.".to_string()
                    };
                    this.prefill_composer_draft(prompt, window, cx);
                },
            ));
        }

        div()
            .w_full()
            .max_w(max_w)
            .px_4()
            .h_flex()
            .flex_wrap()
            .justify_center()
            .gap_2p5()
            .children(cards.into_iter().take(4))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn build_empty_context_card(
        &self,
        id: &'static str,
        icon: Glyph,
        accent: Hsla,
        title: String,
        subtitle: String,
        badge: &'static str,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let colors = self.colors(cx);
        div()
            .id(id)
            .cursor_pointer()
            .w(px(300.))
            .p_3()
            .rounded(px(12.))
            .bg(colors.panel_surface)
            .border_1()
            .border_color(colors.border_subtle)
            .hover(|s| s.bg(colors.hover_row).border_color(colors.border))
            .v_flex()
            .gap_1()
            .on_click(cx.listener(move |this, _, window, cx| {
                on_click(this, window, cx);
            }))
            .child(
                div()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(Icon::new(icon).size(px(14.)).text_color(accent))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(self.ui_px(12.5))
                                    .font_semibold()
                                    .text_color(colors.text)
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_1p5()
                            .py(px(1.))
                            .rounded(px(5.))
                            .bg(colors.surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .text_size(self.ui_px(10.5))
                            .text_color(colors.text_muted)
                            .child(badge),
                    ),
            )
            .child(
                div()
                    .text_size(self.ui_px(11.5))
                    .line_height(px(16.))
                    .text_color(colors.text_muted)
                    .line_clamp(2)
                    .child(subtitle),
            )
            .into_any_element()
    }

    pub(crate) fn prefill_composer_draft(
        &mut self,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay_ui.composer_prediction = None;
        self.draft_state
            .drafts
            .insert(self.session.id.clone(), prompt.clone());
        self.input_state.update(cx, |input, cx| {
            input.set_value(prompt, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }
}
