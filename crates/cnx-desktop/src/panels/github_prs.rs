use super::*;

impl PiDesktopApp {
    pub(super) fn append_github_prs_and_issues(
        &self,
        col: gpui::Stateful<Div>,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let ws_key = crate::workspace_trust::canonical_workspace_key(&self.active_workspace_dir());
        let recent_prs: Vec<desktop_state::RecentReviewedPr> = self
            .preferences
            .recent_reviewed_prs
            .iter()
            .filter(|r| r.workspace_key == ws_key)
            .take(8)
            .cloned()
            .collect();
        let has_recents = !recent_prs.is_empty();
        col
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_medium()
                            .text_color(rgba(colors.foreground_subtle))
                            .child(format!("PR ({})", self.gh.gh_prs.len())),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("gh-pr-noise-preset-btn")
                                    .ghost()
                                    .xsmall()
                                    .tooltip(self.tr(
                                        "循环切换 PR 审查降噪级别（低噪 P0/P1 阻断项 / 标准 / 全量）",
                                        "Cycle PR review noise preset (P0/P1 blockers / Standard / Full)",
                                    ))
                                    .child(
                                        self.preferences
                                            .pr_review_noise_preset
                                            .label(self.language == Language::Chinese),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.preferences.pr_review_noise_preset =
                                            this.preferences.pr_review_noise_preset.next();
                                        this.persist_active_session();
                                        this.notify_review(cx);
                                    })),
                            )
                            .when(has_recents, |r| {
                                r.child(
                                    Button::new("gh-recents-toggle-btn")
                                        .ghost()
                                        .xsmall()
                                        .selected(self.gh.gh_recents_open)
                                        .child(format!(
                                            "{} ({})",
                                            self.tr("最近", "Recents"),
                                            recent_prs.len()
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.gh.gh_recents_open = !this.gh.gh_recents_open;
                                            this.notify_review(cx);
                                        })),
                                )
                            })
                            .when(!self.gh.gh_prs.is_empty(), |r| {
                                r.child(
                                    Button::new("gh-stack-tree-toggle-btn")
                                        .ghost()
                                        .xsmall()
                                        .selected(self.gh.gh_stack_tree_open)
                                        .child(self.tr("依赖树", "Stack"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.gh.gh_stack_tree_open =
                                                !this.gh.gh_stack_tree_open;
                                            this.notify_review(cx);
                                        })),
                                )
                            }),
                    ),
            )
            .when_some(self.overlay_ui.ci_autofix_loop.as_ref(), |col, loop_state| {
                let run_id = loop_state.workflow_run_id;
                let cur_r = loop_state.current_round;
                let max_r = loop_state.max_rounds;
                let terminal = loop_state.is_terminal();
                col.child(
                    div()
                        .id("gh-ci-autofix-loop-banner")
                        .px_2()
                        .py_0p5()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.card_user_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(colors.text_primary))
                                .truncate()
                                .child(if self.language == Language::Chinese {
                                    format!(
                                        "CI 自愈 #{run_id} · {cur_r}/{max_r}{}",
                                        if terminal { " · 已收敛" } else { " · 运行中" }
                                    )
                                } else {
                                    format!(
                                        "CI Autofix #{run_id} · {cur_r}/{max_r}{}",
                                        if terminal { " · halted" } else { " · active" }
                                    )
                                }),
                        )
                        .child(
                            Button::new("gh-ci-autofix-loop-clear")
                                .ghost()
                                .xsmall()
                                .child("×")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overlay_ui.ci_autofix_loop = None;
                                    this.notify_review(cx);
                                })),
                        ),
                )
            })
            .when(self.gh.gh_recents_open && has_recents, |col| {
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_semibold()
                                .text_color(rgba(colors.foreground_subtle))
                                .child(self.tr("最近审阅 PR (Recents)", "Recent Pull Requests")),
                        )
                        .children(recent_prs.into_iter().map(|rec| {
                            let rnum = rec.number;
                            let rurl = rec.url.clone();
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .child(
                                    Button::new(format!("gh-recent-pr-diff-{rnum}"))
                                        .ghost()
                                        .xsmall()
                                        .justify_start()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(11.))
                                                .child(format!("#{rnum} {}", rec.title)),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.load_pr_diff_into_review(rnum, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .child(
                                            Button::new(format!("gh-recent-pr-comments-{rnum}"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("批注", "Comments"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.load_pr_comments_panel(rnum, cx);
                                                })),
                                        )
                                        .when(!rurl.is_empty(), |row| {
                                            row.child(
                                                Button::new(format!("gh-recent-pr-url-{rnum}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(Glyph::ExternalLink)
                                                    .on_click(move |_, _, _| {
                                                        let _ =
                                                            crate::open_external::open_external_url(
                                                                &rurl,
                                                            );
                                                    }),
                                            )
                                        }),
                                )
                        })),
                )
            })
            .when(self.gh.gh_stack_tree_open && !self.gh.gh_prs.is_empty(), |col| {
                let nodes = github::build_stacked_pr_tree(&self.gh.gh_prs);
                let stacked_nums: Vec<u64> = nodes
                    .iter()
                    .filter(|n| n.depth > 0)
                    .map(|n| n.pr_number)
                    .collect();
                let has_stack = !stacked_nums.is_empty();
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_semibold()
                                        .child(self.tr("Stacked PR 关系树", "Stacked PR Dependency Tree")),
                                )
                                .when(has_stack, |r| {
                                    let cascade_ids = stacked_nums.clone();
                                    r.child(
                                        Button::new("gh-stack-cascade-update-btn")
                                            .secondary()
                                            .xsmall()
                                            .disabled(self.gh.gh_stack_busy)
                                            .child(self.tr("级联更新分支", "Cascade Update"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.cascade_update_stacked_prs_action(
                                                    cascade_ids.clone(),
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        )
                        .children(nodes.into_iter().map(|n| {
                            div()
                                .pl(px((n.depth * 14) as f32))
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(10.5))
                                .child(
                                    div()
                                        .font_semibold()
                                        .text_color(rgb(colors.link))
                                        .child(format!("#{}", n.pr_number)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(format!(
                                            "{} ({} -> {})",
                                            n.title, n.head_ref, n.base_ref
                                        )),
                                )
                        })),
                )
            })
            .when(self.gh.gh_prs.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgba(colors.foreground_subtlest))
                        .child(self.tr("暂无 Open PR（点击刷新拉取）", "No open PRs (click Refresh)")),
                )
            })
            .children({
                let gh_q = self
                    .gh
                    .inputs
                    .as_ref()
                    .map(|g| g.gh_filter_input.read(cx).value().trim().to_string())
                    .unwrap_or_default();
                self.gh.gh_prs
                    .iter()
                    .filter(move |pr| {
                        gh_q.is_empty()
                            || crate::workbench::contains_ignore_case(&pr.title, &gh_q)
                            || crate::workbench::contains_ignore_case(&pr.author, &gh_q)
                            || crate::workbench::contains_ignore_case(&pr.head_ref, &gh_q)
                            || matches_hash_number_query(pr.number, &gh_q)
                    })
                    .map(|pr| {
                let pr_num = pr.number;
                let pr_checkout = pr.clone();
                let pr_wt = pr.clone();
                let pr_fix = pr.clone();
                let pr_url = pr.url.clone();
                let comments = self
                    .gh.gh_selected_pr_comments
                    .iter()
                    .find(|(n, _)| *n == pr_num)
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default();
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_semibold()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("#{} {}", pr.number, pr.title)),
                            )
                            .child(
                                Button::new(format!("gh-open-pr-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(Glyph::ExternalLink)
                                    .on_click(move |_, _, _| {
                                        let _ = crate::open_external::open_external_url(&pr_url);
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgba(colors.foreground_subtle))
                            .child(format!(
                                "@{} · {} -> {} · {}",
                                pr.author, pr.head_ref, pr.base_ref, pr.checks_summary
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(
                                Button::new(format!("gh-wt-review-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("Worktree 检出", "Checkout WT"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.checkout_pr_to_worktree(
                                            pr_checkout.clone(),
                                            true,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-ai-review-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.is_executing || self.gh.gh_loading)
                                    .child(self.tr("AI 审查 Diff", "AI Review PR"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.trigger_pr_ai_review(pr_wt.clone(), window, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-comments-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("拉取批注", "Comments"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.load_pr_comments_panel(pr_num, cx);
                                    })),
                            )
                            .child({
                                let pr_checks_draft = pr.clone();
                                Button::new(format!("gh-fix-in-checks-draft-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_loading)
                                    .tooltip(self.tr(
                                        "拉取失败的 CI 日志并预填修复草稿到输入框（不自动发送）",
                                        "Fetch failing CI logs into composer draft without auto-sending",
                                    ))
                                    .child(self.tr("准备修 CI 草稿", "Fix in Checks"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.prepare_pr_fix_in_checks_draft(
                                            pr_checks_draft.clone(),
                                            cx,
                                        );
                                    }))
                            })
                            .child(
                                Button::new(format!("gh-fix-ci-{pr_num}"))
                                    .secondary()
                                    .xsmall()
                                    .disabled(self.is_executing)
                                    .child(self.tr("修批注与 CI 报错", "Fix Feedback + CI"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.overlay_ui.ci_autofix_loop = Some(
                                            cnx_app::github::CiAutofixLoopState::start(
                                                pr_fix.number,
                                                3,
                                                &pr_fix.checks_summary,
                                            ),
                                        );
                                        this.fix_pr_with_comments_and_ci(pr_fix.clone(), cx);
                                    })),
                            )
                            .child({
                                let pr_watch = pr.clone();
                                Button::new(format!("gh-watch-pr-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("监控 CI 与评论", "Watch CI & Comments"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.watch_github_pr(pr_watch.clone(), cx);
                                    }))
                            })
                            .child(
                                Button::new(format!("gh-inspect-diff-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_loading)
                                    .child(self.tr("审阅 Diff", "Inspect Diff"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.load_pr_diff_into_review(pr_num, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-checkout-local-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_loading)
                                    .tooltip("gh pr checkout")
                                    .child("Checkout")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.checkout_gh_pr_locally_action(pr_num, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-annotations-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_loading)
                                    .child(self.tr("CI 批注", "Annotations"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.load_pr_annotations_action(pr_num, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-pr-timeline-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_timeline_target == Some(pr_num))
                                    .disabled(self.gh.gh_timeline_busy)
                                    .child("Timeline")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.fetch_gh_timeline_action(pr_num, cx);
                                    })),
                            )
                            .when(pr.is_draft, |row| {
                                row.child(
                                    Button::new(format!("gh-ready-{pr_num}"))
                                        .secondary()
                                        .xsmall()
                                        .disabled(self.gh.gh_loading)
                                        .child(self.tr("标记 Ready", "Mark Ready"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.mark_pr_ready_action(pr_num, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new(format!("gh-merge-strat-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.gh.pr_merge_strategy.label())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let all = github::PrMergeStrategy::ALL;
                                        let idx = all
                                            .iter()
                                            .position(|s| *s == this.gh.pr_merge_strategy)
                                            .unwrap_or(0);
                                        this.gh.pr_merge_strategy = all[(idx + 1) % all.len()];
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-merge-{pr_num}"))
                                    .primary()
                                    .xsmall()
                                    .disabled(self.gh.gh_loading)
                                    .child(self.tr("合并 PR", "Merge"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.merge_github_pr_action(pr_num, cx);
                                    })),
                            )
                            .when(!pr.is_draft, |row| {
                                row.child(
                                    Button::new(format!("gh-to-draft-{pr_num}"))
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.gh.gh_loading)
                                        .child(self.tr("转回 Draft", "Convert to Draft"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.convert_pr_to_draft_action(pr_num, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new(format!("gh-meta-edit-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_pr_meta_target == Some(pr_num))
                                    .child(self.tr("标签 / Reviewer", "Labels / Reviewers"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.gh.gh_pr_meta_target = if this.gh.gh_pr_meta_target == Some(pr_num) {
                                            None
                                        } else {
                                            Some(pr_num)
                                        };
                                        this.notify_review(cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-pr-close-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_loading)
                                    .child(self.tr("关闭 PR", "Close PR"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_pr_state_action(pr_num, true, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-pr-update-branch-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_loading)
                                    .tooltip("gh pr update-branch")
                                    .child(self.tr("同步分支", "Update Branch"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_gh_pr_branch_action(pr_num, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-pr-auto-merge-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.gh.gh_loading)
                                    .child("Auto-Merge")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_gh_pr_auto_merge_action(pr_num, true, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gh-pr-commits-{pr_num}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(self.gh.gh_pr_commits_target == Some(pr_num))
                                    .child("Commits")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.inspect_gh_pr_commits_action(pr_num, cx);
                                    })),
                            ),
                    )
                    .when(self.gh.gh_pr_commits_target == Some(pr_num), |card| {
                        card.child(
                            div()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgba(colors.card_user_bg))
                                .v_flex()
                                .gap(px(2.))
                                .when(self.gh.gh_pr_commits.is_empty(), |c| {
                                    c.child(div().text_size(px(10.)).child("Loading or no commits"))
                                })
                                .children(self.gh.gh_pr_commits.iter().take(12).map(|cm| {
                                    div()
                                        .text_size(px(10.5))
                                        .truncate()
                                        .child(format!("{} · {} ({})", cm.oid_short, cm.message_headline, cm.author))
                                })),
                        )
                    })
                    .when(self.gh.gh_pr_meta_target == Some(pr_num), |card| {
                        let Some(gh_inputs) = self.gh.inputs.as_ref() else {
                            return card;
                        };
                        card.child(
                            div()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgba(colors.card_user_bg))
                                .v_flex()
                                .gap(px(4.))
                                .child(Input::new(&gh_inputs.gh_pr_labels_input).h(px(26.)))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(div().flex_1().child(Input::new(&gh_inputs.gh_pr_reviewers_input).h(px(26.))))
                                        .child(
                                            Button::new(format!("gh-meta-codeowners-{pr_num}"))
                                                .ghost()
                                                .xsmall()
                                                .child("CODEOWNERS")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.apply_codeowners_to_pr_reviewers_action(
                                                        window, cx,
                                                    );
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .justify_end()
                                        .gap(px(4.))
                                        .child(
                                            Button::new(format!("gh-meta-cancel-{pr_num}"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("取消", "Cancel"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.gh.gh_pr_meta_target = None;
                                                    this.notify_review(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("gh-meta-apply-{pr_num}"))
                                                .primary()
                                                .xsmall()
                                                .disabled(self.gh.gh_loading)
                                                .child(self.tr("应用元数据", "Apply"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.submit_pr_metadata_edit_action(pr_num, window, cx);
                                                })),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .v_flex()
                            .gap(px(4.))
                            .pt_1()
                            .border_t_1()
                            .border_color(rgba(colors.card_border))
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(github::PrReviewEvent::ALL.into_iter().enumerate().map(|(eidx, ev)| {
                                        let active = self.gh.gh_review_event == ev;
                                        Button::new(format!("gh-rev-ev-{pr_num}-{eidx}"))
                                            .ghost()
                                            .xsmall()
                                            .selected(active)
                                            .child(ev.label())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.gh.gh_review_event = ev;
                                                cx.notify();
                                            }))
                                    }))
                                    .child(
                                        Button::new(format!("gh-submit-review-{pr_num}"))
                                            .primary()
                                            .xsmall()
                                            .disabled(self.gh.gh_loading)
                                            .child(format!(
                                                "{} ({})",
                                                self.tr("提交 Review", "Submit Review"),
                                                self.review.comments.len()
                                            ))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.submit_pr_review_action(pr_num, window, cx);
                                            })),
                                    ),
                            )
                            .when_some(self.gh.inputs.as_ref(), |box_el, gh_inputs| {
                                box_el.child(Input::new(&gh_inputs.gh_review_body_input).h(px(28.)))
                            }),
                    )
                    .when(!comments.is_empty(), |card| {
                        card.child(
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .pt_1()
                                .border_t_1()
                                .border_color(rgba(colors.card_border))
                                .children(comments.into_iter().take(6).map(|c| {
                                    let cid = c.id;
                                    let tid = c.thread_id.clone();
                                    let resolved = c.resolved;
                                    let c_for_ai = c.clone();
                                    let reply_active =
                                        self.gh.pr_reply_target == Some((pr_num, cid));
                                    div()
                                        .v_flex()
                                        .gap(px(3.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(colors.foreground_subtle))
                                                        .child(format!(
                                                            "{}{}:{} (@{}): {}",
                                                            if resolved { "[Resolved] " } else { "" },
                                                            c.path,
                                                            c.line.unwrap_or(0),
                                                            c.author,
                                                            c.body.chars().take(120).collect::<String>()
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .gap(px(2.))
                                                        .child(
                                                            Button::new(format!("pr-c-reply-{pr_num}-{cid}"))
                                                                .ghost()
                                                                .xsmall()
                                                                .child(self.tr("回复", "Reply"))
                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                    this.begin_reply_pr_comment(
                                                                        pr_num,
                                                                        cid,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                        .when_some(tid, |row, thread_id| {
                                                            row.child(
                                                                Button::new(format!(
                                                                    "pr-c-resolve-{pr_num}-{cid}"
                                                                ))
                                                                .ghost()
                                                                .xsmall()
                                                                .child(if resolved {
                                                                    self.tr("重开", "Reopen")
                                                                } else {
                                                                    self.tr("解决", "Resolve")
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.toggle_pr_thread_resolved(
                                                                            pr_num,
                                                                            thread_id.clone(),
                                                                            !resolved,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        })
                                                         .child(
                                                            Button::new(format!("pr-c-fix-{pr_num}-{cid}"))
                                                                .ghost()
                                                                .xsmall()
                                                                .child(self.tr("AI 修", "Fix"))
                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                    this.fix_pr_comment_with_agent(
                                                                        pr_num,
                                                                        c_for_ai.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                        .when_some(
                                                            github::extract_pr_suggestion_block(&c.body)
                                                                .zip(c.line)
                                                                .filter(|_| !c.path.trim().is_empty()),
                                                            |row, (sug_text, sug_line)| {
                                                                let sug_path = c.path.clone();
                                                                row.child(
                                                                    Button::new(format!(
                                                                        "pr-c-apply-sug-{pr_num}-{cid}"
                                                                    ))
                                                                    .secondary()
                                                                    .xsmall()
                                                                    .disabled(self.gh.gh_loading)
                                                                    .child(self.tr("应用建议", "Apply Sug"))
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.apply_pr_comment_suggestion_action(
                                                                                sug_path.clone(),
                                                                                sug_line,
                                                                                sug_text.clone(),
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                            },
                                                        ),
                                                ),
                                        )
                                        .when(reply_active, |col| {
                                            col.when_some(self.gh.inputs.as_ref(), |col, gh_inputs| {
                                                col.child(
                                                    div()
                                                        .h_flex()
                                                        .gap(px(4.))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .child(Input::new(&gh_inputs.pr_reply_input).h(px(24.))),
                                                        )
                                                        .child(
                                                            Button::new(format!("pr-c-send-{pr_num}-{cid}"))
                                                                .primary()
                                                                .xsmall()
                                                                .child(self.tr("发送", "Send"))
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.submit_pr_comment_reply(cx);
                                                                })),
                                                        )
                                                        .child(
                                                            Button::new(format!("pr-c-cancel-{pr_num}-{cid}"))
                                                                .ghost()
                                                                .xsmall()
                                                                .child("×")
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.gh.pr_reply_target = None;
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                )
                                            })
                                        })
                                })),
                        )
                    })
                    .when_some(self.gh.gh_pr_annotations.get(&pr_num).cloned().filter(|v| !v.is_empty()), |card, anns| {
                        card.child(
                            div()
                                .v_flex()
                                .gap(px(3.))
                                .pt_1()
                                .border_t_1()
                                .border_color(rgba(colors.card_border))
                                .children(anns.into_iter().take(8).enumerate().map(|(aidx, ann)| {
                                    let ann_path = ann.path.clone();
                                    let ann_line = (ann.start_line > 0).then_some(ann.start_line);
                                    let level_color = if ann.annotation_level.eq_ignore_ascii_case("failure") {
                                        colors.workflow_error
                                    } else {
                                        colors.workflow_active
                                    };
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(11.))
                                                .text_color(rgb(level_color))
                                                .child(format!(
                                                    "[{0}] {1}:{2} {3}: {4}",
                                                    ann.annotation_level,
                                                    ann.path,
                                                    ann.start_line,
                                                    ann.title,
                                                    ann.message.chars().take(120).collect::<String>()
                                                )),
                                        )
                                        .when(!ann_path.is_empty(), |row| {
                                            row.child(
                                                Button::new(format!("gh-ann-open-{pr_num}-{aidx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(self.tr("打开", "Open"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.open_file_preview_with_line(
                                                            ann_path.clone(),
                                                            ann_line,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                        })
                                })),
                        )
                    })
                    .when(self.gh.gh_timeline_target == Some(pr_num), |card| {
                        card.child(
                            div()
                                .id(format!("gh-pr-timeline-scroll-{pr_num}"))
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .pt_1()
                                .border_t_1()
                                .border_color(rgba(colors.card_border))
                                .v_flex()
                                .gap(px(2.))
                                .when(self.gh.gh_timeline_events.is_empty(), |b| {
                                    b.child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(if self.gh.gh_timeline_busy {
                                                self.tr("正在加载 Timeline…", "Loading timeline…")
                                            } else {
                                                self.tr("暂无时间线事件", "No timeline events")
                                            }),
                                    )
                                })
                                .children(self.gh.gh_timeline_events.iter().map(|ev| {
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(if ev.detail.is_empty() {
                                            format!("{} · @{}", ev.event, ev.actor)
                                        } else {
                                            format!("{} · @{} · {}", ev.event, ev.actor, ev.detail)
                                        })
                                })),
                        )
                    })
            })
            .collect::<Vec<_>>()
            })
            .child(
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .text_color(rgb(colors.text_primary))
                                    .child(self.tr("新建 GitHub Issue", "New GitHub Issue")),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .child(
                                        Button::new("gh-load-issue-tpls")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("模板", "Templates"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_gh_issue_templates_action(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("gh-fill-issue-diag")
                                            .ghost()
                                            .xsmall()
                                            .tooltip(self.tr("填入脱敏环境诊断报告", "Fill redacted diagnostic report"))
                                            .child(self.tr("填入诊断", "Diag"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.fill_issue_with_diagnostic_report_action(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("gh-create-issue-btn")
                                            .primary()
                                            .xsmall()
                                            .disabled(self.gh.gh_loading)
                                            .child(self.tr("创建 Issue", "Create Issue"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.create_github_issue_action(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .when(!self.gh.gh_issue_templates.is_empty(), |box_el| {
                        box_el.child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .children(self.gh.gh_issue_templates.iter().enumerate().map(|(tidx, tpl)| {
                                    let t_clone = tpl.clone();
                                    Button::new(format!("gh-issue-tpl-{tidx}"))
                                        .ghost()
                                        .xsmall()
                                        .child(tpl.name.clone())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_gh_issue_template_action(t_clone.clone(), window, cx);
                                        }))
                                })),
                        )
                    })
                    .when_some(self.gh.inputs.as_ref(), |box_el, gh_inputs| {
                        box_el
                            .child(Input::new(&gh_inputs.gh_new_issue_title_input).h(px(26.)))
                            .child(Input::new(&gh_inputs.gh_new_issue_body_input).h(px(26.)))
                            .child(Input::new(&gh_inputs.gh_new_issue_labels_input).h(px(24.)))
                    }),
            )
            .child(
                div()
                    .pt_2()
                    .text_size(px(12.))
                    .font_medium()
                    .text_color(rgba(colors.foreground_subtle))
                    .child(format!("Open Issues ({})", self.gh.gh_issues.len())),
            )
            .children({
                let gh_q = self
                    .gh
                    .inputs
                    .as_ref()
                    .map(|g| g.gh_filter_input.read(cx).value().trim().to_string())
                    .unwrap_or_default();
                self.gh.gh_issues
                    .iter()
                    .filter(move |issue| {
                        gh_q.is_empty()
                            || crate::workbench::contains_ignore_case(&issue.title, &gh_q)
                            || crate::workbench::contains_ignore_case(&issue.author, &gh_q)
                            || issue
                                .labels
                                .iter()
                                .any(|l| crate::workbench::contains_ignore_case(l, &gh_q))
                            || matches_hash_number_query(issue.number, &gh_q)
                    })
                    .map(|issue| {
                let issue_num = issue.number;
                let issue_go = issue.clone();
                let open_comments = self.gh.gh_issue_comments_open == Some(issue_num);
                let issue_comments = if open_comments {
                    self.gh.gh_issue_comments
                        .get(&issue_num)
                        .cloned()
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .v_flex()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .truncate()
                                            .child(format!("#{issue_num} {}", issue.title)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(format!("@{}", issue.author)),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .child(
                                        Button::new(format!("gh-issue-comments-{issue_num}"))
                                            .ghost()
                                            .xsmall()
                                            .selected(open_comments)
                                            .child(self.tr("评论", "Comments"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_gh_issue_comments_action(issue_num, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("gh-issue-timeline-{issue_num}"))
                                            .ghost()
                                            .xsmall()
                                            .selected(self.gh.gh_timeline_target == Some(issue_num))
                                            .disabled(self.gh.gh_timeline_busy)
                                            .child("Timeline")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.fetch_gh_timeline_action(issue_num, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("gh-issue-meta-{issue_num}"))
                                            .ghost()
                                            .xsmall()
                                            .selected(self.gh.gh_issue_meta_target == Some(issue_num))
                                            .child(self.tr("标签/指派", "Labels/Assign"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.gh.gh_issue_meta_target =
                                                    if this.gh.gh_issue_meta_target == Some(issue_num) {
                                                        None
                                                    } else {
                                                        Some(issue_num)
                                                    };
                                                this.notify_review(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("gh-issue-close-{issue_num}"))
                                            .ghost()
                                            .xsmall()
                                            .disabled(self.gh.gh_loading)
                                            .child(self.tr("关闭", "Close"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.close_gh_issue_action(issue_num, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("gh-issue-wt-{issue_num}"))
                                            .primary()
                                            .xsmall()
                                            .child("Worktree")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.start_issue_worktree_task(
                                                    issue_go.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .when(self.gh.gh_issue_meta_target == Some(issue_num), |card| {
                        let Some(gh_inputs) = self.gh.inputs.as_ref() else {
                            return card;
                        };
                        card.child(
                            div()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgba(colors.card_user_bg))
                                .v_flex()
                                .gap(px(4.))
                                .child(Input::new(&gh_inputs.gh_issue_labels_input).h(px(24.)))
                                .child(Input::new(&gh_inputs.gh_issue_assignees_input).h(px(24.)))
                                .child(
                                    div()
                                        .h_flex()
                                        .justify_end()
                                        .gap(px(4.))
                                        .child(
                                            Button::new(format!("gh-issue-meta-apply-{issue_num}"))
                                                .primary()
                                                .xsmall()
                                                .disabled(self.gh.gh_loading)
                                                .child(self.tr("应用", "Apply"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.submit_gh_issue_metadata_action(
                                                        issue_num, window, cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    .when(open_comments, |card| {
                        card.child(
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .pt_1()
                                .border_t_1()
                                .border_color(rgba(colors.card_border))
                                .children(issue_comments.into_iter().take(6).map(|cm| {
                                    div()
                                        .p(px(4.))
                                        .rounded(px(4.))
                                        .bg(rgb(colors.panel_bg))
                                        .v_flex()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .child(format!("@{}", cm.author)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .child(cm.body),
                                        )
                                }))
                                .when_some(self.gh.inputs.as_ref(), |card_el, gh_inputs| {
                                    card_el.child(
                                        div()
                                            .h_flex()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .child(Input::new(&gh_inputs.gh_issue_reply_input).h(px(24.))),
                                            )
                                            .child(
                                                Button::new(format!("gh-issue-reply-send-{issue_num}"))
                                                    .secondary()
                                                    .xsmall()
                                                    .disabled(self.gh.gh_loading)
                                                    .child(self.tr("发送", "Send"))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.post_gh_issue_comment_action(
                                                            issue_num, window, cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                }),
                        )
                    })
                    .when(self.gh.gh_timeline_target == Some(issue_num), |card| {
                        card.child(
                            div()
                                .id(format!("gh-issue-timeline-scroll-{issue_num}"))
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .pt_1()
                                .border_t_1()
                                .border_color(rgba(colors.card_border))
                                .v_flex()
                                .gap(px(2.))
                                .when(self.gh.gh_timeline_events.is_empty(), |b| {
                                    b.child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(if self.gh.gh_timeline_busy {
                                                self.tr("正在加载 Timeline…", "Loading timeline…")
                                            } else {
                                                self.tr("暂无时间线事件", "No timeline events")
                                            }),
                                    )
                                })
                                .children(self.gh.gh_timeline_events.iter().map(|ev| {
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(if ev.detail.is_empty() {
                                            format!("{} · @{}", ev.event, ev.actor)
                                        } else {
                                            format!("{} · @{} · {}", ev.event, ev.actor, ev.detail)
                                        })
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect::<Vec<_>>()
            })
    }
}
