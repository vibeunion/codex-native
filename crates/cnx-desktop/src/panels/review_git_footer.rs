use super::*;

impl PiDesktopApp {
    pub(super) fn review_git_footer(&self, colors: &ThemeColors, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .flex_shrink_0()
            .gap(px(6.))
            .pt(px(4.))
            .border_t_1()
            .border_color(rgba(colors.card_border))
            .when(!self.review.comments.is_empty(), |box_col| {
                let count = self.review.comments.len();
                box_col.child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(rgba(colors.card_user_bg))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(colors.text_primary))
                                .child(if self.language == Language::Chinese {
                                    format!("{count} 条行内评论")
                                } else {
                                    format!("{count} inline comment(s)")
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(
                                    Button::new("review-comments-copy-md")
                                        .ghost()
                                        .small()
                                        .child(self.tr("复制 MD", "Copy MD"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.copy_review_comments_markdown_action(cx);
                                        })),
                                )
                                .child(
                                    Button::new("review-comments-clear")
                                        .ghost()
                                        .small()
                                        .child(self.tr("清空", "Clear"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.review.comments.clear();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("review-comments-send")
                                        .primary()
                                        .small()
                                        .disabled(self.is_executing)
                                        .child(self.tr("发给 Agent", "Send to Agent"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_review_comments_to_agent(cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(!self.review_ui.review_action_notice.is_empty(), |box_col| {
                box_col.child(
                    div()
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(rgba(colors.card_user_bg))
                        .text_size(px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.review_ui.review_action_notice.clone()),
                )
            })
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .children(
                        ["feat:", "fix:", "refactor:", "test:", "docs:", "chore:"]
                            .into_iter()
                            .map(|pfx| {
                                Button::new(format!("commit-pfx-{pfx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(pfx)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_commit_prefix_action(pfx, window, cx);
                                    }))
                            }),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(120.))
                            .child(Input::new(&self.review_ui.review_commit_input).h(px(30.))),
                    )
                    .child(
                        Button::new("review-ai-commit-btn")
                            .ghost()
                            .small()
                            .flex_shrink_0()
                            .disabled(
                                self.review_ui.ai_commit_busy || self.review_ui.review_action_busy,
                            )
                            .tooltip(self.tr(
                                "由 AI 根据 Diff 生成 Commit 与 PR 标题",
                                "Generate Commit & PR title with AI",
                            ))
                            .icon(Glyph::Sparkles)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.generate_ai_commit_and_pr(window, cx);
                            })),
                    )
                    .child(
                        Button::new("review-secret-scan-btn")
                            .ghost()
                            .small()
                            .flex_shrink_0()
                            .disabled(self.git_tools.staged_secret_scan_busy)
                            .tooltip(self.tr(
                                "扫描暂存区是否意外包含密钥或私钥",
                                "Scan staged diff for leaked secrets or private keys",
                            ))
                            .child(self.tr("密钥预检", "Secret Scan"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.scan_staged_secrets_action(cx);
                            })),
                    )
                    .child(
                        Button::new("review-commit-btn")
                            .primary()
                            .small()
                            .flex_shrink_0()
                            .disabled(self.review_ui.review_action_busy)
                            .child(self.tr("提交", "Commit"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.commit_review_changes(window, cx);
                            })),
                    ),
            )
            .when(!self.git_tools.staged_secret_findings.is_empty(), |col| {
                col.child(
                    div()
                        .id("review-staged-secret-findings-scroll")
                        .p(px(6.))
                        .max_h(px(88.))
                        .overflow_y_scroll()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(colors.destructive_border))
                        .bg(rgba(colors.destructive_surface))
                        .v_flex()
                        .gap(px(3.))
                        .children(
                            self.git_tools
                                .staged_secret_findings
                                .iter()
                                .enumerate()
                                .map(|(sidx, f)| {
                                    let fpath = f.file_path.clone();
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(10.5))
                                                .text_color(rgb(colors.workflow_error))
                                                .child(format!(
                                                    "[{}] {}:{} ({})",
                                                    f.kind,
                                                    f.file_path,
                                                    f.line_number,
                                                    f.masked_excerpt
                                                )),
                                        )
                                        .child(
                                            Button::new(format!("secret-unstage-{sidx}"))
                                                .danger()
                                                .xsmall()
                                                .child(self.tr("取消暂存", "Unstage"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.unstage_review_file(fpath.clone(), cx);
                                                })),
                                        )
                                }),
                        ),
                )
            })
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(100.))
                            .child(Input::new(&self.review_ui.review_pr_title_input).h(px(28.))),
                    )
                    .child(
                        icon_button(
                            "review-fetch-btn",
                            "git fetch --prune",
                            Glyph::CloudDownload,
                        )
                        .disabled(self.review_ui.review_action_busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fetch_review_remote_action(cx);
                        })),
                    )
                    .child(
                        icon_button(
                            "review-pull-btn",
                            "git pull --rebase --autostash",
                            Glyph::Download,
                        )
                        .disabled(self.review_ui.review_action_busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pull_review_branch_action(cx);
                        })),
                    )
                    .child(
                        icon_button(
                            "review-push-btn",
                            self.tr("推送分支", "Push"),
                            Glyph::Upload,
                        )
                        .disabled(self.review_ui.review_action_busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.push_review_changes(cx);
                        })),
                    )
                    .child(
                        icon_button(
                            "review-pr-btn",
                            self.tr("创建 PR", "Create PR"),
                            Glyph::GitPullRequest,
                        )
                        .disabled(self.review_ui.review_action_busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.create_review_pr(cx);
                        })),
                    )
                    .child(
                        icon_button(
                            "review-ai-findings-btn",
                            self.tr("AI 审查", "AI Review"),
                            Glyph::Sparkles,
                        )
                        .secondary()
                        .disabled(self.is_executing)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run_structured_ai_review(cx);
                        })),
                    )
                    .child(
                        icon_button(
                            "review-undo-soft-btn",
                            "git reset --soft HEAD~1",
                            Glyph::Undo2,
                        )
                        .disabled(self.review_ui.review_action_busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.undo_last_commit_soft_action(cx);
                        })),
                    )
                    .child(
                        icon_button(
                            "review-amend-btn",
                            "git commit --amend",
                            Glyph::GitCommitHorizontal,
                        )
                        .disabled(self.review_ui.review_action_busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.amend_last_commit_action(window, cx);
                        })),
                    )
                    .child(
                        icon_button(
                            "review-advanced-git-toggle",
                            if self.git_tools.git_bisect_state.active {
                                self.tr("高级 Git (Bisect)", "Advanced Git (Bisect)")
                            } else {
                                self.tr("高级 Git 工具", "Advanced Git")
                            },
                            Glyph::SlidersHorizontal,
                        )
                        .selected(self.review_ui.review_advanced_git_open)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_review_advanced_git_action(window, cx);
                        })),
                    ),
            )
            .when(self.review_ui.review_advanced_git_open, |box_col| {
                self.append_review_git_advanced_tools(box_col, colors, cx)
            })
    }
}
