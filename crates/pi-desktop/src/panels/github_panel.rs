use super::*;

impl PiDesktopApp {
    pub(super) fn github_panel(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        let col = div()
            .id("github-panel-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .child("GitHub PRs & Issues (gh CLI)"),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("gh-branch-prot-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_loading)
                                    .tooltip(self.tr("查看当前分支保护规则", "Inspect branch protection rules"))
                                    .child(self.tr("分支保护", "Protection"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_gh_branch_protection_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("gh-toggle-create-pr")
                                    .primary()
                                    .xsmall()
                                    .child(if self.gh.pr_create_open {
                                        self.tr("收起 PR", "Close")
                                    } else {
                                        self.tr("+ 创建 PR", "+ Create PR")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.gh.pr_create_open = !this.gh.pr_create_open;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("gh-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_loading)
                                    .child(if self.gh.gh_loading {
                                        self.tr("加载中...", "Loading...")
                                    } else {
                                        self.tr("刷新", "Refresh")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_github_panel(cx);
                                    })),
                            ),
                    ),
            )
            .when_some(self.gh.inputs.as_ref(), |col, gh_inputs| {
                col.child(Input::new(&gh_inputs.gh_filter_input).h(px(26.)))
            })
            .when_some(self.gh.gh_branch_protection.clone(), |col, bp| {
                col.child(
                    div()
                        .px_2()
                        .py(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .text_size(px(10.5))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(format!(
                            "Branch `{}`: {} approvals · checks [{}] · enforce_admins={} · force_push={}",
                            bp.branch,
                            bp.required_approvals,
                            if bp.required_checks.is_empty() {
                                "none".to_string()
                            } else {
                                bp.required_checks.join(", ")
                            },
                            bp.enforce_admins,
                            bp.allow_force_pushes
                        )),
                )
            })
            .when(!self.gh.gh_branch_protection_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.gh.gh_branch_protection_notice.clone()),
                )
            })
            .when(self.gh.pr_create_open, |col| {
                col.child(
                    div()
                        .p_3()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_semibold()
                                        .child(self.tr("创建并推送 Pull Request", "Push & Create PR")),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("gh-pr-ai-draft")
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("AI 草拟", "AI Draft"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.draft_pr_with_ai_action(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("gh-pr-llm-draft")
                                                .ghost()
                                                .xsmall()
                                                .tooltip(self.tr(
                                                    "调用 AI 生成高质量 PR 描述草稿",
                                                    "Ask AI in composer to draft PR title & body",
                                                ))
                                                .child(self.tr("LLM 起草", "Ask AI"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.ask_ai_to_draft_pr_action(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("gh-pr-load-template")
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("加载模板", "Template"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.load_pr_template_action(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("gh-pr-draft-mode")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.gh.pr_draft_mode)
                                                .child("Draft")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.gh.pr_draft_mode = !this.gh.pr_draft_mode;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .when_some(self.gh.inputs.as_ref(), |col, gh_inputs| {
                            col.child(Input::new(&gh_inputs.pr_title_input).h(px(28.)))
                                .child(Input::new(&gh_inputs.pr_base_input).h(px(28.)))
                                .child(
                                    div().h(px(72.)).child(
                                        gpui_kit::component::input::Textarea::new(
                                            &gh_inputs.pr_body_input,
                                        )
                                        .h_full(),
                                    ),
                                )
                        })
                        .child(
                            Button::new("gh-pr-submit-create")
                                .primary()
                                .small()
                                .disabled(self.gh.gh_loading)
                                .child(self.tr("推送分支并创建 PR", "Push & Create PR"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.create_github_pr_action(window, cx);
                                })),
                        ),
                )
            })
            .when(!self.gh.gh_error.is_empty(), |col| {
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .bg(rgba(colors.destructive_surface))
                        .text_size(px(11.))
                        .text_color(rgb(colors.workflow_error))
                        .child(self.gh.gh_error.clone()),
                )
            })
            .when(!self.review.comments.is_empty(), |col| {
                let first_pr = self.gh.gh_prs.first().map(|p| p.number);
                if let Some(pr_num) = first_pr {
                    col.child(
                        Button::new("gh-publish-local-comments")
                            .secondary()
                            .small()
                            .child(format!(
                                "{} -> PR #{pr_num}",
                                self.tr("将本地 Review 批注发布到 GitHub", "Publish local review comments")
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.publish_review_comments_to_pr(pr_num, cx);
                            })),
                    )
                } else {
                    col
                }
            });
        let col = self.append_github_prs_and_issues(col, colors, cx);
        let col = self.append_github_actions(col, colors, cx);
        let col = self.append_github_more_tools(col, colors, cx);
        col.into_any_element()
    }
}
