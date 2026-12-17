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
        let is_diff_tab = self.overlay_ui.right_panel_tab == RightPanelTab::Diff;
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
                    .child(self.active_right_panel_title()),
            )
            .when(is_diff_tab && !self.review.branches.is_empty(), |row| {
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
                                .max_w(px(140.))
                                .child(Icon::new(Glyph::GitBranch).size(px(11.5)).flex_shrink_0())
                                .child(div().truncate().child(branch_label.clone()))
                                .child(Icon::new(Glyph::ChevronDown).size(px(11.5))),
                        )
                        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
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
            .when_some(
                self.review
                    .upstream_sync
                    .clone()
                    .filter(|s| is_diff_tab && (s.ahead > 0 || s.behind > 0)),
                |row, sync| {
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
                            } else {
                                rgb(colors.accent_green)
                            })
                            .child(format!("↑{} ↓{}", sync.ahead, sync.behind)),
                    )
                },
            )
            .child(div().flex_1())
            .when(is_diff_tab, |row| {
                row.child(self.review_diff_options_menu(cx)).child(
                    icon_button(
                        "refresh-review",
                        self.tr("刷新", "Refresh"),
                        Glyph::RefreshCw,
                    )
                    .disabled(self.review.loading)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_review(cx))),
                )
            })
            .child(
                icon_button("close-review", self.tr("关闭", "Close"), Glyph::X)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_review(window, cx))),
            );

        let changed_files_count = self.review.files.len();
        let diff_tab_label: SharedString = if changed_files_count > 0 {
            format!("{} ({changed_files_count})", self.tr("变更", "Changes")).into()
        } else {
            self.tr("变更", "Changes").into()
        };

        let tabs_bar = div()
            .h_flex()
            .items_center()
            .justify_between()
            .gap(px(4.))
            .px_3()
            .py(px(6.))
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .child(
                div().h_flex().items_center().gap(px(4.)).children(
                    [
                        (RightPanelTab::Summary, self.tr("摘要", "Summary").into()),
                        (RightPanelTab::Diff, diff_tab_label),
                        (RightPanelTab::Files, self.tr("文件", "Files").into()),
                        (RightPanelTab::Preview, self.tr("预览", "Preview").into()),
                    ]
                    .into_iter()
                    .map(|(tab, label): (RightPanelTab, SharedString)| {
                        Button::new(format!("rp-tab-{tab:?}"))
                            .ghost()
                            .xsmall()
                            .h(px(26.))
                            .px(px(9.))
                            .rounded(px(6.))
                            .selected(self.overlay_ui.right_panel_tab == tab)
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.overlay_ui.right_panel_tab = tab;
                                this.notify_review(cx);
                            }))
                    }),
                ),
            )
            .child(self.review_secondary_tabs_menu(colors, cx));

        if !is_diff_tab {
            let panel_body = match self.overlay_ui.right_panel_tab {
                RightPanelTab::Summary => self.summary_panel_body(cx),
                RightPanelTab::Files => self.files_browser_panel(colors, cx),
                RightPanelTab::Search => self.workspace_search_panel(colors, cx),
                RightPanelTab::Preview => self.dev_server_preview_panel(colors, cx),
                RightPanelTab::GitHub => self.github_panel(colors, cx),
                RightPanelTab::Worktrees => self.worktrees_panel(colors, cx),
                RightPanelTab::Checkpoints => self.checkpoints_panel(colors, cx),
                RightPanelTab::Problems => self.problems_panel(colors, cx),
                RightPanelTab::Diff => unreachable!(),
            };
            return div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .h_full()
                .min_w_0()
                .bg(rgb(colors.root_bg))
                .child(header)
                .child(tabs_bar)
                .child(panel_body)
                .into_any_element();
        }

        let local_sec_findings = if let Some(ref sel) = self.review.selected {
            if !self.review.diff.trim().is_empty() {
                review::audit_diff_security_impact(&[(sel.clone(), self.review.diff.clone())])
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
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
            .when(!local_sec_findings.is_empty(), |col| {
                let first = &local_sec_findings[0];
                let cnt = local_sec_findings.len();
                let findings_for_ai = local_sec_findings.clone();
                col.child(
                    div()
                        .id("local-diff-security-banner")
                        .mx_3()
                        .mt_2()
                        .px_3()
                        .py_1p5()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.destructive_surface))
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
                                .gap(px(5.))
                                .min_w_0()
                                .text_size(px(11.5))
                                .text_color(rgb(colors.workflow_error))
                                .child(crate::brand_icons::vector_micro_icon(
                                    crate::brand_icons::VectorMicroGlyph::Shield,
                                    12.,
                                    colors.workflow_error,
                                ))
                                .child(
                                    div().min_w_0().truncate().child(
                                        if self.language == Language::Chinese {
                                            format!(
                                                "安全提示 ({cnt})：`{}`:L{} — {}",
                                                first.file, first.line, first.title_zh
                                            )
                                        } else {
                                            format!(
                                                "Security ({cnt}): `{}`:L{} — {}",
                                                first.file, first.line, first.title_en
                                            )
                                        },
                                    ),
                                ),
                        )
                        .child(
                            Button::new("local-diff-sec-fix-ai")
                                .secondary()
                                .xsmall()
                                .child(self.tr("AI 修复隐患", "Fix with AI"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let bullets: Vec<String> = findings_for_ai
                                        .iter()
                                        .take(12)
                                        .map(|f| {
                                            format!(
                                                "- [{} {}] `{}`:L{} — {}",
                                                f.severity.label_en(),
                                                f.rule_id,
                                                f.file,
                                                f.line,
                                                f.title_en
                                            )
                                        })
                                        .collect();
                                    let prompt = format!(
                                        "Audit and remediate these security findings in the active workspace diff:\n{}",
                                        bullets.join("\n")
                                    );
                                    this.prefill_composer_draft(prompt, window, cx);
                                })),
                        ),
                )
            })
            .child(content)
            .child(div().px_3().pb_3().child(git_footer))
            .into_any_element()
    }
}
