use super::*;

impl PiDesktopApp {
    pub fn review_view(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let raw_query = self.review_ui.review_search.read(cx).value();
        let files: Vec<&str> = if raw_query.is_empty() {
            self.review.files.iter().map(String::as_str).collect()
        } else {
            let query = raw_query.to_lowercase();
            self.review
                .files
                .iter()
                .map(String::as_str)
                .filter(|path| cnx_protocol::util::contains_ignore_case(path, &query))
                .collect()
        };
        let state = review_panel_state(
            self.review.loading,
            self.review.error.is_some(),
            files.len(),
        );
        let branch_label = if self.review.active_branch.is_empty() {
            "git".to_string()
        } else {
            self.review.active_branch.clone()
        };
        let header = div()
            .h_flex()
            .items_center()
            .h(px(48.))
            .px_3()
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .gap_2()
            .child(
                div()
                    .text_size(self.ui_text(14.))
                    .font_semibold()
                    .text_color(rgb(colors.text_primary))
                    .child(self.tr("审查变更", "Review changes")),
            )
            .when(!self.review.branches.is_empty(), |row| {
                let branches = self.review.branches.clone();
                let active_branch = self.review.active_branch.clone();
                let app = cx.entity().downgrade();
                row.child(
                    Button::new("review-branch-picker")
                        .ghost()
                        .small()
                        .h(px(26.))
                        .px(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .rounded(px(6.))
                        .disabled(self.review_ui.review_action_busy)
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(12.))
                                .text_color(rgba(colors.foreground_subtle))
                                .max_w(px(130.))
                                .child(div().truncate().child(branch_label.clone()))
                                .child(Icon::new(Glyph::ChevronDown).size(px(12.))),
                        )
                        .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                            for b in &branches {
                                let b_name = b.clone();
                                let app = app.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(b_name.clone())
                                        .checked(active_branch == b_name)
                                        .on_click(move |_, _, cx| {
                                            let b_name = b_name.clone();
                                            let _ = app.update(cx, |this, cx| {
                                                this.switch_review_branch(b_name, cx);
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                )
            })
            .when_some(self.review.upstream_sync.clone(), |row, sync| {
                row.child(
                    div()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(999.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.card_user_bg))
                        .text_size(px(10.5))
                        .text_color(if sync.behind > 0 {
                            rgb(colors.workflow_error)
                        } else if sync.ahead > 0 {
                            rgb(colors.accent_green)
                        } else {
                            rgba(colors.foreground_subtle)
                        })
                        .child(format!("↑{} ↓{}", sync.ahead, sync.behind)),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("review-all-files-toggle")
                    .ghost()
                    .small()
                    .h(px(24.))
                    .px(px(6.))
                    .selected(self.review_ui.review_all_files_mode)
                    .tooltip(self.tr("切换 单文件 / 多文件总览", "Toggle Single / All Files Diff"))
                    .child(if self.review_ui.review_all_files_mode {
                        self.tr("全文件", "All Files")
                    } else {
                        self.tr("单文件", "Single")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_review_all_files_mode(cx);
                    })),
            )
            .when(self.review_ui.review_all_files_mode, |hdr| {
                hdr.child(
                    Button::new("review-expand-all-btn")
                        .ghost()
                        .small()
                        .h(px(24.))
                        .px(px(6.))
                        .child(self.tr("全展开", "Expand"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.expand_all_review_files(cx);
                        })),
                )
                .child(
                    Button::new("review-collapse-all-btn")
                        .ghost()
                        .small()
                        .h(px(24.))
                        .px(px(6.))
                        .child(self.tr("全折叠", "Collapse"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.collapse_all_review_files(cx);
                        })),
                )
            })
            .child(
                Button::new("review-layout-toggle")
                    .ghost()
                    .small()
                    .h(px(24.))
                    .px(px(6.))
                    .tooltip(self.tr("切换 单栏 / 并排对比", "Toggle Unified / Split Diff"))
                    .child(if self.review.layout == review::DiffViewLayout::Split {
                        self.tr("并排", "Split")
                    } else {
                        self.tr("单栏", "Unified")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.review.layout = match this.review.layout {
                            review::DiffViewLayout::Unified => review::DiffViewLayout::Split,
                            review::DiffViewLayout::Split => review::DiffViewLayout::Unified,
                        };
                        cx.notify();
                    })),
            )
            .child(
                Button::new("review-context-lines-btn")
                    .ghost()
                    .small()
                    .h(px(24.))
                    .px(px(6.))
                    .tooltip(self.tr(
                        "切换 Diff 上下文行数 (U3 / U10 / U25)",
                        "Cycle Diff Context Lines (U3 / U10 / U25)",
                    ))
                    .child(format!("U{}", self.review.effective_context_lines()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cycle_review_context_lines_action(cx);
                    })),
            )
            .child(
                icon_button(
                    "popout-review",
                    self.tr("弹出独立 Diff 窗口", "Pop out Diff window"),
                    Glyph::ExternalLink,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let ws = this.active_workspace_dir();
                    let lang = this.language;
                    crate::popout_window::open_popout_diff(ws, lang, cx);
                })),
            )
            .child(
                icon_button(
                    "refresh-review",
                    self.tr("刷新", "Refresh"),
                    Glyph::RefreshCw,
                )
                .disabled(self.review.loading)
                .on_click(cx.listener(|this, _, _, cx| this.refresh_review(cx))),
            )
            .child(
                icon_button("close-review", self.tr("关闭", "Close"), Glyph::X)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_review(window, cx))),
            );
        let tabs_bar = div()
            .h_flex()
            .items_center()
            .gap(px(2.))
            .px_3()
            .py(px(6.))
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .children(
                [
                    (RightPanelTab::Diff, self.tr("Diff", "Diff")),
                    (RightPanelTab::Files, self.tr("文件树", "Files")),
                    (RightPanelTab::Search, self.tr("搜索", "Search")),
                    (RightPanelTab::Preview, self.tr("预览", "Preview")),
                    (RightPanelTab::GitHub, "GitHub"),
                    (RightPanelTab::Worktrees, "Worktrees"),
                    (RightPanelTab::Checkpoints, self.tr("快照", "Checkpoints")),
                    (RightPanelTab::Problems, self.tr("问题", "Problems")),
                ]
                .into_iter()
                .map(|(tab, label)| {
                    Button::new(format!("rp-tab-{tab:?}"))
                        .ghost()
                        .xsmall()
                        .selected(self.overlay_ui.right_panel_tab == tab)
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overlay_ui.right_panel_tab = tab;
                            match tab {
                                RightPanelTab::GitHub
                                    if this.gh.gh_prs.is_empty()
                                        && this.gh.gh_issues.is_empty()
                                        && !this.gh.gh_loading =>
                                {
                                    this.refresh_github_panel(cx);
                                }
                                RightPanelTab::Worktrees
                                    if this.ws_ops.worktree_entries.is_empty()
                                        && !this.ws_ops.worktree_loading =>
                                {
                                    this.refresh_worktrees_panel(cx);
                                }
                                RightPanelTab::Problems
                                    if this.ws_ops.problems_diagnostics.is_empty()
                                        && !this.ws_ops.problems_loading =>
                                {
                                    this.refresh_problems_panel(cx);
                                }
                                _ => {}
                            }
                            this.notify_review(cx);
                        }))
                }),
            );

        if self.overlay_ui.right_panel_tab != RightPanelTab::Diff {
            let panel_body = match self.overlay_ui.right_panel_tab {
                RightPanelTab::Files => self.files_browser_panel(colors, cx),
                RightPanelTab::Search => self.workspace_search_panel(colors, cx),
                RightPanelTab::Preview => self.dev_server_preview_panel(colors, cx),
                RightPanelTab::GitHub => self.github_panel(colors, cx),
                RightPanelTab::Worktrees => self.worktrees_panel(colors, cx),
                RightPanelTab::Checkpoints => self.checkpoints_panel(colors, cx),
                RightPanelTab::Problems => self.problems_panel(colors, cx),
                RightPanelTab::Diff => unreachable!(),
            };
            let alt_header = div()
                .h_flex()
                .items_center()
                .h(px(44.))
                .px_3()
                .border_b_1()
                .border_color(rgba(colors.card_border))
                .justify_between()
                .child(
                    div()
                        .text_size(self.ui_text(14.))
                        .font_semibold()
                        .text_color(rgb(colors.text_primary))
                        .child(self.tr("工作区助手", "Workspace Inspector")),
                )
                .child(
                    icon_button("close-right-panel", self.tr("关闭", "Close"), Glyph::X).on_click(
                        cx.listener(|this, _, window, cx| this.toggle_review(window, cx)),
                    ),
                );
            return div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .h_full()
                .min_w_0()
                .bg(rgb(colors.root_bg))
                .child(alt_header)
                .child(tabs_bar)
                .child(panel_body)
                .into_any_element();
        }

        let content = self.review_diff_content(&files, state, colors, cx);
        let git_footer = self.review_git_footer(colors, cx);
        div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .h_full()
            .min_w_0()
            .bg(rgb(colors.root_bg))
            .child(header)
            .child(tabs_bar)
            .child(content)
            .child(div().px_3().pb_3().child(git_footer))
            .into_any_element()
    }
}
