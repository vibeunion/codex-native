use super::*;

impl PiDesktopApp {
    pub(super) fn review_diff_content(
        &self,
        files: &[&str],
        state: ReviewPanelState,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let controls_inner = div()
            .v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        action("review-mode-last-turn", self.tr("本轮", "This turn"), Glyph::File)
                            .selected(
                                self.review.mode == review::ReviewMode::LastTurn
                                    && self.review_ui.review_turn_id.is_none(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.review.mode = review::ReviewMode::LastTurn;
                                this.review_ui.review_turn_id = None;
                                this.review.selected = None;
                                this.refresh_review(cx);
                            })),
                    )
                    .child(
                        action("review-mode-task", self.tr("当前任务", "Task"), Glyph::File)
                            .selected(
                                self.review.mode == review::ReviewMode::LastTurn
                                    && self.review_ui.review_turn_id.as_deref()
                                        == Some("__task__"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.review.mode = review::ReviewMode::LastTurn;
                                this.review_ui.review_turn_id = Some("__task__".into());
                                this.review.selected = None;
                                this.refresh_review(cx);
                            })),
                    )
                    .child(
                        action("review-mode-unstaged", self.tr("未暂存", "Working tree"), Glyph::File)
                            .selected(self.review.mode == review::ReviewMode::Unstaged)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.review.mode = review::ReviewMode::Unstaged;
                                this.review_ui.review_turn_id = None;
                                this.review.selected = None;
                                this.refresh_review(cx);
                            })),
                    )
                    .child(
                        action("review-mode-staged", self.tr("已暂存", "Staged"), Glyph::File)
                            .selected(self.review.mode == review::ReviewMode::Staged)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.review.mode = review::ReviewMode::Staged;
                                this.review_ui.review_turn_id = None;
                                this.review.selected = None;
                                this.refresh_review(cx);
                            })),
                    )
                    .child(
                        action("review-mode-untracked", self.tr("未跟踪", "Untracked"), Glyph::File)
                            .selected(self.review.mode == review::ReviewMode::Untracked)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.review.mode = review::ReviewMode::Untracked;
                                this.review_ui.review_turn_id = None;
                                this.review.selected = None;
                                this.refresh_review(cx);
                            })),
                    )
                    .child(
                        action("review-mode-branch", self.tr("分支对比", "Branch"), Glyph::File)
                            .selected(self.review.mode == review::ReviewMode::Branch)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.review.mode = review::ReviewMode::Branch;
                                this.review_ui.review_turn_id = None;
                                this.review.selected = None;
                                this.refresh_review(cx);
                            })),
                    )
            .when(self.review.mode == review::ReviewMode::LastTurn, |col| {
                let latest_user = self
                    .session
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.role == cnx_runtime::Role::User)
                    .map(|m| m.id.clone());
                let hint = match self.review_ui.review_turn_id.as_deref() {
                    Some("__task__") => self
                        .tr(
                            "当前任务范围：按本会话涉及的文件过滤当前工作区差异。",
                            "Task scope: current workspace diff filtered to files touched in this session.",
                        )
                        .to_string(),
                    Some(turn_id) if latest_user.as_deref() != Some(turn_id) => self
                        .tr(
                            "历史轮次：仅按该轮涉及的文件过滤当前工作区差异，可能包含后续修改；并非该轮精确快照。",
                            "Historical turn: current workspace diff filtered to that turn's files; later edits may be included and this is not an exact snapshot.",
                        )
                        .to_string(),
                    _ => self
                        .tr(
                            "本轮范围：仅显示本轮涉及的文件的当前工作区差异。",
                            "This turn: current workspace diff filtered to files touched in this turn.",
                        )
                        .to_string(),
                };
                col.child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded(px(6.))
                        .bg(rgb(colors.card_bg))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .text_size(self.ui_px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(hint),
                )
            })
            .when(!self.project_overrides.additional_workspaces.is_empty(), |col| {
                let primary_path = self.active_workspace_dir().display().to_string();
                let primary_name = self
                    .active_workspace_dir()
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("primary")
                    .to_string();
                let active_filter = self.aux_ui.review_repo_scope_filter.clone();
                let extras = self.project_overrides.additional_workspaces.clone();
                col.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            Button::new("review-repo-scope-all")
                                .ghost()
                                .xsmall()
                                .selected(active_filter.is_none())
                                .child(self.tr("全部仓库", "All repos"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.aux_ui.review_repo_scope_filter = None;
                                    this.review.selected = None;
                                    this.refresh_review(cx);
                                    cx.notify();
                                })),
                        )
                        .child({
                            let p_path = primary_path.clone();
                            Button::new("review-repo-scope-primary")
                                .ghost()
                                .xsmall()
                                .selected(active_filter.as_deref() == Some(primary_path.as_str()))
                                .child(primary_name)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.aux_ui.review_repo_scope_filter = Some(p_path.clone());
                                    this.review.selected = None;
                                    this.refresh_review(cx);
                                    cx.notify();
                                }))
                        })
                        .children(extras.into_iter().enumerate().map(|(ridx, extra_path)| {
                            let repo_lbl = std::path::Path::new(&extra_path)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or(extra_path.as_str())
                                .to_string();
                            let sel = active_filter.as_deref() == Some(extra_path.as_str());
                            Button::new(format!("review-repo-scope-extra-{ridx}"))
                                .ghost()
                                .xsmall()
                                .selected(sel)
                                .child(repo_lbl)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.aux_ui.review_repo_scope_filter =
                                        Some(extra_path.clone());
                                    this.review.selected = None;
                                    this.refresh_review(cx);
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
                        .gap(px(4.))
                        .mt(px(4.))
                        .child(
                            Button::new("review-ignore-ws-btn")
                                .ghost()
                                .xsmall()
                                .selected(self.review.ignore_whitespace)
                                .child(self.tr("忽略空白 -w", "Ignore WS (-w)"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.review.ignore_whitespace = !this.review.ignore_whitespace;
                                    this.refresh_review(cx);
                                })),
                        )
                        .child(
                            Button::new("review-open-checkpoints-btn")
                                .ghost()
                                .xsmall()
                                .tooltip(self.tr(
                                    "查看与恢复工作区快照",
                                    "View and restore workspace checkpoints",
                                ))
                                .child(self.tr("快照", "Checkpoints"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overlay_ui.right_panel_tab = RightPanelTab::Checkpoints;
                                    this.notify_review(cx);
                                })),
                        )
                        .child(
                            Button::new("review-prev-hunk-btn")
                                .ghost()
                                .xsmall()
                                .child(self.tr("↑ 上一处", "↑ Hunk"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step_review_hunk(-1, cx);
                                })),
                        )
                        .child(
                            Button::new("review-next-hunk-btn")
                                .ghost()
                                .xsmall()
                                .child(self.tr("↓ 下一处", "↓ Hunk"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step_review_hunk(1, cx);
                                })),
                        )
                        .child(
                            Button::new("review-toolbar-more-btn")
                                .ghost()
                                .xsmall()
                                .selected(self.overlay_ui.review_toolbar_more_open)
                                .child(self.tr("⋯ 补丁与基准", "⋯ Patch & Base"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overlay_ui.review_toolbar_more_open =
                                        !this.overlay_ui.review_toolbar_more_open;
                                    this.notify_review(cx);
                                })),
                        )
                        .when(self.overlay_ui.review_toolbar_more_open, |row| {
                            row.child(
                                Button::new("review-copy-patch-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.review_ui.review_action_busy)
                                    .child(self.tr("复制 Patch", "Copy Patch"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_review_workspace_patch_action(true, cx);
                                    })),
                            )
                            .child(
                                Button::new("review-export-patch-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.review_ui.review_action_busy)
                                    .child(self.tr("导出 .patch", "Export .patch"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_review_workspace_patch_action(false, cx);
                                    })),
                            )
                            .child(
                                Button::new("review-apply-clip-patch-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.review_ui.review_action_busy)
                                    .child(self.tr("应用剪贴板 Patch", "Apply Clipboard Patch"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.apply_clipboard_patch_action(cx);
                                    })),
                            )
                        }),
                ),
            )
            .when(
                self.review.mode == review::ReviewMode::Branch
                    && self.overlay_ui.review_toolbar_more_open,
                |col| {
                let mut candidates: Vec<(Option<String>, String)> = vec![
                    (None, "Auto".into()),
                    (Some("HEAD~1".into()), "HEAD~1".into()),
                    (Some("HEAD~3".into()), "HEAD~3".into()),
                ];
                for br in self.review.branches.iter().take(4) {
                    if !candidates.iter().any(|(_, l)| l == br) {
                        candidates.push((Some(br.clone()), br.clone()));
                    }
                }
                col.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child("Base:"),
                        )
                        .children(candidates.into_iter().enumerate().map(|(bidx, (val, lbl))| {
                            let active = self.review_ui.review_custom_base_ref == val;
                            Button::new(format!("rev-base-{bidx}"))
                                .ghost()
                                .xsmall()
                                .selected(active)
                                .child(lbl)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_review_custom_base(val.clone(), cx);
                                }))
                        })),
                )
            })
            .when(true, |col| {
                let msg_refs: Vec<&cnx_runtime::Message> = self.session.messages.iter().collect();
                let touched = crate::file_summary::collect_session_touched_files(
                    &msg_refs,
                    self.task_states.get(&self.session.id),
                );
                if touched.is_empty() {
                    col
                } else {
                    col.child(
                        div()
                            .p(px(6.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .bg(rgb(colors.card_bg))
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_semibold()
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("本线程改动", "Thread Touched"),
                                        touched.len()
                                    )),
                            )
                            .children(touched.into_iter().take(16).enumerate().map(
                                |(tidx, (fpath, hits))| {
                                    let jump = fpath.clone();
                                    let short_name = std::path::Path::new(&fpath)
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or(&fpath)
                                        .to_string();
                                    Button::new(format!("rev-touched-{tidx}"))
                                        .ghost()
                                        .xsmall()
                                        .tooltip(fpath.clone())
                                        .child(if hits > 1 {
                                            format!("{short_name} ×{hits}")
                                        } else {
                                            short_name
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_file_preview_with_line(
                                                jump.clone(),
                                                None,
                                                cx,
                                            );
                                        }))
                                },
                            )),
                    )
                }
            })
            .when(
                self.review_ui.review_rebase_in_progress || review::is_rebase_in_progress(&self.active_workspace_dir()),
                |col| {
                    let busy = self.review_ui.review_action_busy;
                    col.child(
                        div()
                            .p(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .bg(rgba(colors.card_user_bg))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_semibold()
                                    .text_color(rgb(colors.workflow_active))
                                    .child(self.tr("Git Rebase 进行中", "Git Rebase in Progress")),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap(px(4.))
                                    .child(
                                        Button::new("review-rebase-continue-btn")
                                            .primary()
                                            .xsmall()
                                            .disabled(busy)
                                            .child(self.tr("继续变基", "Continue"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.rebase_continue_or_abort_action(false, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("review-rebase-abort-btn")
                                            .danger()
                                            .xsmall()
                                            .disabled(busy)
                                            .child(self.tr("中止变基", "Abort"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.rebase_continue_or_abort_action(true, cx);
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when(!self.review.conflicts.is_empty(), |col| {
                let conflict_list = self.review.conflicts.clone();
                let busy = self.review_ui.review_action_busy || self.is_executing;
                col.child(
                    div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.destructive_surface))
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_semibold()
                                        .text_color(rgb(colors.workflow_error))
                                        .child(format!(
                                            "{} ({})",
                                            self.tr("检测到 Git 合并冲突", "Merge Conflicts Detected"),
                                            conflict_list.len()
                                        )),
                                )
                                .child(
                                    Button::new("conflict-ai-resolve-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(busy)
                                        .child(self.tr("AI 解决全部冲突", "Resolve with AI"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ask_agent_resolve_conflicts(cx);
                                        })),
                                ),
                        )
                        .children(conflict_list.into_iter().map(|cpath| {
                            let p_ours = cpath.clone();
                            let p_theirs = cpath.clone();
                            let hunks: &[review::ConflictHunk] = self
                                .review
                                .conflict_hunks
                                .get(&cpath)
                                .map(Vec::as_slice)
                                .unwrap_or(&[]);
                            div()
                                .v_flex()
                                .gap(px(4.))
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
                                                .truncate()
                                                .text_size(px(11.))
                                                .child(format!("{} ({} hunks)", cpath, hunks.len())),
                                        )
                                        .child(
                                            Button::new(format!("conf-ours-{cpath}"))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child(self.tr("全部保留当前", "All Ours"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.resolve_conflict_file_action(
                                                        p_ours.clone(),
                                                        true,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("conf-theirs-{cpath}"))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child(self.tr("全部采用传入", "All Theirs"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.resolve_conflict_file_action(
                                                        p_theirs.clone(),
                                                        false,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                                .when(!hunks.is_empty(), |box_col| {
                                    box_col.children(hunks.iter().enumerate().take(6).map(
                                        |(hidx, hunk)| {
                                            let cp1 = cpath.clone();
                                            let cp2 = cpath.clone();
                                            let cp3 = cpath.clone();
                                            let preview: String = hunk
                                                .ours
                                                .lines()
                                                .next()
                                                .unwrap_or("")
                                                .chars()
                                                .take(36)
                                                .collect();
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .pl(px(8.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(10.))
                                                        .text_color(rgba(colors.foreground_subtle))
                                                        .child(format!("#{} {preview}", hidx + 1)),
                                                )
                                                .child(
                                                    Button::new(format!("ch-o-{cpath}-{hidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .disabled(busy)
                                                        .child(self.tr("保留当前", "Ours"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.resolve_conflict_hunk_action(
                                                                cp1.clone(),
                                                                hidx,
                                                                review::ConflictResolutionChoice::Ours,
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    Button::new(format!("ch-t-{cpath}-{hidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .disabled(busy)
                                                        .child(self.tr("采用传入", "Theirs"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.resolve_conflict_hunk_action(
                                                                cp2.clone(),
                                                                hidx,
                                                                review::ConflictResolutionChoice::Theirs,
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    Button::new(format!("ch-b-{cpath}-{hidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .disabled(busy)
                                                        .child(self.tr("合并保留", "Both"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.resolve_conflict_hunk_action(
                                                                cp3.clone(),
                                                                hidx,
                                                                review::ConflictResolutionChoice::Both,
                                                                cx,
                                                            );
                                                        })),
                                                )
                                        },
                                    ))
                                })
                        })),
                )
            })
            .when_some(self.review.pr_status.clone(), |col, pr| {
                let pr_url = pr.url.clone();
                let pr_feedback = review::format_pr_feedback_prompt(&pr);
                col.child(
                    div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.card_user_bg))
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
                                        .truncate()
                                        .text_size(px(12.))
                                        .font_semibold()
                                        .child(format!("PR #{} · {}", pr.number, pr.title)),
                                )
                                .child(
                                    Button::new("open-pr-url")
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
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_features(crate::theme::tabular_nums())
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(format!(
                                            "{} · ✓{} ✗{} …{}",
                                            pr.state,
                                            pr.checks_passed,
                                            pr.checks_failed,
                                            pr.checks_pending
                                        )),
                                )
                                .child(
                                    Button::new("send-pr-feedback")
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.is_executing)
                                        .child(self.tr("修 PR 反馈", "Fix PR Feedback"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.submit_prompt(pr_feedback.clone(), cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(!self.project_overrides.additional_workspaces.is_empty(), |col| {
                let extra_count = self.project_overrides.additional_workspaces.len();
                let busy = self.sync_remote.multi_root_busy;
                col.child(
                    div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.card_user_bg))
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
                                        .text_size(px(12.))
                                        .font_semibold()
                                        .child(format!(
                                            "{} ({})",
                                            self.tr("多仓库协同", "Multi-Root Workspaces"),
                                            extra_count
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("mr-refresh-btn")
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child(self.tr("刷新", "Refresh"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.refresh_multi_root_statuses(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("mr-batch-commit-btn")
                                                .secondary()
                                                .xsmall()
                                                .disabled(busy)
                                                .child(self.tr("批量提交", "Batch Commit"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.batch_commit_multi_root_repos(window, cx);
                                                })),
                                        ),
                                ),
                        )
                        .children(self.sync_remote.multi_root_statuses.iter().map(|st| {
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(format!(
                                    "• {} [{}] · {} changed",
                                    st.name,
                                    st.branch,
                                    st.changed_files.len()
                                ))
                        }))
                        .when(!self.sync_remote.multi_root_notice.is_empty(), |box_div| {
                            box_div.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(self.sync_remote.multi_root_notice.clone()),
                            )
                        }),
                )
            })
            .child(Input::new(&self.review_ui.review_search).h(px(32.)))
            .child({
                let active_servers: Vec<String> = self
                    .ws_ops.lsp_servers
                    .iter()
                    .filter(|s| s.available)
                    .map(|s| {
                        if s.running {
                            format!("{}*", s.language)
                        } else {
                            s.language.clone()
                        }
                    })
                    .collect();
                let diags = &self.ws_ops.lsp_diagnostics;
                div()
                    .p(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgba(colors.card_user_bg))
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
                                    .text_size(px(11.))
                                    .font_medium()
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(if active_servers.is_empty() {
                                        format!(
                                            "{} ({})",
                                            self.tr("LSP 诊断", "LSP Diagnostics"),
                                            diags.len()
                                        )
                                    } else {
                                        format!(
                                            "LSP [{}] ({})",
                                            active_servers.join(", "),
                                            diags.len()
                                        )
                                    }),
                            )
                            .child(
                                Button::new("lsp-refresh-diags-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.ws_ops.lsp_loading)
                                    .child(if self.ws_ops.lsp_loading {
                                        self.tr("检查中...", "Scanning...")
                                    } else {
                                        self.tr("刷新 LSP", "Check LSP")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_lsp_diagnostics_action(cx);
                                    })),
                            ),
                    )
                    .when_some(self.lsp_availability_notice(), |box_div, notice| {
                        box_div.child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(notice),
                        )
                    })
                    .when(!diags.is_empty(), |box_div| {
                        box_div.children(diags.iter().take(6).enumerate().map(
                            |(didx, d)| {
                                let sev_color = if d.severity == "error" {
                                    rgb(colors.workflow_error)
                                } else {
                                    rgb(0xf59e0b)
                                };
                                let df = d.file.clone();
                                let dl = d.line;
                                Button::new(format!("lsp-diag-jump-{didx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .font_semibold()
                                                    .text_color(sev_color)
                                                    .child(d.severity.to_uppercase()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .truncate()
                                                    .child(format!(
                                                        "{}:{} {}",
                                                        d.file, d.line, d.message
                                                    )),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.jump_to_lsp_diagnostic_action(
                                            df.clone(),
                                            dl,
                                            cx,
                                        );
                                    }))
                            },
                        ))
                    })
            })
            .when(
                !self.review_ui.ai_review_notice.is_empty()
                    || self.review_ui.ai_review_findings.iter().any(|f| !f.dismissed),
                |col| {
                    let visible_findings: Vec<(usize, crate::review::AiReviewFinding)> = self
                        .review_ui.ai_review_findings
                        .iter()
                        .cloned()
                        .enumerate()
                        .filter(|(_, f)| !f.dismissed)
                        .collect();
                    col.child(
                        div()
                            .p(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .bg(rgba(colors.card_user_bg))
                            .v_flex()
                            .gap(px(6.))
                            .when(!self.review_ui.ai_review_notice.is_empty(), |box_div| {
                                box_div.child(
                                    div()
                                        .text_size(px(11.))
                                        .font_medium()
                                        .text_color(rgb(colors.link))
                                        .child(self.review_ui.ai_review_notice.clone()),
                                )
                            })
                            .children(visible_findings.into_iter().map(|(idx, f)| {
                                let sev_col = match f.severity {
                                    crate::review::ReviewSeverity::P0 => rgb(colors.workflow_error),
                                    crate::review::ReviewSeverity::P1 => rgb(0xf59e0b),
                                    crate::review::ReviewSeverity::P2 => rgb(colors.link),
                                    crate::review::ReviewSeverity::Nit => rgba(colors.foreground_subtle),
                                };
                                div()
                                    .p(px(6.))
                                    .rounded(px(6.))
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
                                            .gap(px(4.))
                                            .child(
                                                Button::new(format!("ai-find-jump-{idx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .child(
                                                                div()
                                                                    .px(px(4.))
                                                                    .rounded(px(4.))
                                                                    .text_size(px(10.))
                                                                    .font_semibold()
                                                                    .text_color(sev_col)
                                                                    .child(f.severity.label()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .font_medium()
                                                                    .truncate()
                                                                    .child(format!(
                                                                        "{}:{} {}",
                                                                        f.file, f.line, f.title
                                                                    )),
                                                            ),
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.jump_to_ai_review_finding(idx, cx);
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .gap(px(2.))
                                                    .child(
                                                        Button::new(format!("ai-find-fix-{idx}"))
                                                            .secondary()
                                                            .xsmall()
                                                            .disabled(self.is_executing)
                                                            .child(self.tr("修复", "Fix"))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.fix_ai_review_finding(
                                                                        idx, cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new(format!("ai-find-pr-{idx}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .child("PR")
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.post_ai_review_finding_to_pr(idx, cx);
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new(format!(
                                                            "ai-find-dismiss-{idx}"
                                                        ))
                                                        .ghost()
                                                        .xsmall()
                                                        .child("×")
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.dismiss_ai_review_finding(
                                                                    idx, cx,
                                                                );
                                                            },
                                                        )),
                                                    ),
                                            ),
                                    )
                                    .when(!f.body.trim().is_empty(), |card| {
                                        card.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .child(f.body),
                                        )
                                    })
                            })),
                    )
                },
            );
        // Header controls scroll independently inside a capped area so they can
        // never squash into each other (or into the file list / diff body) when
        // the inspector pane is short.
        let controls = div()
            .id("review-diff-controls-scroll")
            .v_flex()
            .flex_shrink_0()
            .max_h(px(172.))
            .min_w_0()
            .overflow_y_scroll()
            .child(controls_inner);
        let content = div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p_3()
            .gap_3()
            .child(controls);
        self.append_review_diff_workspace_pane(content, files, state, colors, cx)
    }

    pub(super) fn active_right_panel_title(&self) -> &'static str {
        match self.overlay_ui.right_panel_tab {
            RightPanelTab::Summary => self.tr("摘要", "Summary"),
            RightPanelTab::Diff => self.tr("变更", "Changes"),
            RightPanelTab::Files => self.tr("文件", "Files"),
            RightPanelTab::Preview => self.tr("预览", "Preview"),
            RightPanelTab::Search => self.tr("全文搜索", "Search"),
            RightPanelTab::GitHub => "GitHub",
            RightPanelTab::Worktrees => "Worktrees",
            RightPanelTab::Checkpoints => self.tr("快照", "Checkpoints"),
            RightPanelTab::Problems => self.tr("问题", "Problems"),
            RightPanelTab::Logs => self.tr("诊断日志", "Logs"),
        }
    }

    pub(super) fn review_diff_options_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app = cx.entity().downgrade();
        let all_files = self.review_ui.review_all_files_mode;
        let is_split = self.review.layout == review::DiffViewLayout::Split;
        let word_wrap = self.preferences.diff_word_wrap;
        let collapse_tests = self.preferences.collapse_test_files_by_default;
        let ctx_lines = self.review.effective_context_lines();
        let has_files = !self.review.files.is_empty();

        let unified_lbl = self.tr("单栏视图 (Unified)", "Unified diff");
        let split_lbl = self.tr("并排对比 (Split)", "Split diff");
        let wrap_lbl = self.tr("自动换行", "Word wrap");
        let single_file_lbl = self.tr("单文件视图", "Single file view");
        let all_files_lbl = self.tr("多文件总览", "All files overview");
        let collapse_tests_lbl = self.tr("默认折叠测试文件", "Collapse test files by default");
        let expand_all_lbl = self.tr("展开全部文件", "Expand all files");
        let collapse_all_lbl = self.tr("折叠全部文件", "Collapse all files");
        let u3_lbl = self.tr("上下文：3 行 (U3)", "Context: 3 lines (U3)");
        let u10_lbl = self.tr("上下文：10 行 (U10)", "Context: 10 lines (U10)");
        let u25_lbl = self.tr("上下文：25 行 (U25)", "Context: 25 lines (U25)");
        let popout_lbl = self.tr("弹出独立 Diff 窗口", "Pop out Diff window");

        let has_non_default = is_split || all_files || word_wrap || ctx_lines != 3;

        icon_button(
            "review-diff-options",
            self.tr("Diff 显示选项", "Diff display options"),
            Glyph::SlidersHorizontal,
        )
        .selected(has_non_default)
        .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
            let app_u = app.clone();
            let app_s = app.clone();
            let app_w = app.clone();
            let app_sf = app.clone();
            let app_af = app.clone();
            let app_ct = app.clone();
            let app_pop = app.clone();

            let mut menu = menu
                .item(PopupMenuItem::new(unified_lbl).checked(!is_split).on_click(
                    move |_, _, cx| {
                        let _ = app_u.update(cx, |this, cx| {
                            this.review.layout = review::DiffViewLayout::Unified;
                            this.notify_review(cx);
                        });
                    },
                ))
                .item(
                    PopupMenuItem::new(split_lbl)
                        .checked(is_split)
                        .on_click(move |_, _, cx| {
                            let _ = app_s.update(cx, |this, cx| {
                                this.review.layout = review::DiffViewLayout::Split;
                                this.notify_review(cx);
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(wrap_lbl)
                        .checked(word_wrap)
                        .on_click(move |_, _, cx| {
                            let _ = app_w.update(cx, |this, cx| {
                                this.toggle_diff_word_wrap_action(cx);
                            });
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(single_file_lbl)
                        .checked(!all_files)
                        .on_click(move |_, _, cx| {
                            let _ = app_sf.update(cx, |this, cx| {
                                if this.review_ui.review_all_files_mode {
                                    this.toggle_review_all_files_mode(cx);
                                }
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(all_files_lbl)
                        .checked(all_files)
                        .on_click(move |_, _, cx| {
                            let _ = app_af.update(cx, |this, cx| {
                                if !this.review_ui.review_all_files_mode {
                                    this.toggle_review_all_files_mode(cx);
                                }
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(collapse_tests_lbl)
                        .checked(collapse_tests)
                        .on_click(move |_, _, cx| {
                            let _ = app_ct.update(cx, |this, cx| {
                                this.toggle_collapse_test_files_by_default_action(cx);
                            });
                        }),
                );

            if has_files {
                let app_ex = app.clone();
                let app_co = app.clone();
                menu = menu
                    .item(
                        PopupMenuItem::new(expand_all_lbl).on_click(move |_, _, cx| {
                            let _ = app_ex.update(cx, |this, cx| {
                                this.expand_all_review_files(cx);
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new(collapse_all_lbl).on_click(move |_, _, cx| {
                            let _ = app_co.update(cx, |this, cx| {
                                this.collapse_all_review_files(cx);
                            });
                        }),
                    );
            }

            menu = menu.separator();
            for (lines, lbl) in [(3usize, u3_lbl), (10usize, u10_lbl), (25usize, u25_lbl)] {
                let app_ctx = app.clone();
                menu = menu.item(
                    PopupMenuItem::new(lbl)
                        .checked(ctx_lines == lines)
                        .on_click(move |_, _, cx| {
                            let _ = app_ctx.update(cx, |this, cx| {
                                this.set_review_context_lines_action(lines, cx);
                            });
                        }),
                );
            }

            menu.separator()
                .item(PopupMenuItem::new(popout_lbl).on_click(move |_, _, cx| {
                    let _ = app_pop.update(cx, |this, cx| {
                        let ws = this.active_workspace_dir();
                        let lang = this.language;
                        crate::popout_window::open_popout_diff(ws, lang, cx);
                    });
                }))
        })
    }

    pub(super) fn review_secondary_tabs_menu(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_tab = self.overlay_ui.right_panel_tab;
        let secondary_label = match active_tab {
            RightPanelTab::Search => Some(self.tr("搜索", "Search")),
            RightPanelTab::GitHub => Some("GitHub"),
            RightPanelTab::Worktrees => Some("Worktrees"),
            RightPanelTab::Checkpoints => Some(self.tr("快照", "Checkpoints")),
            RightPanelTab::Problems => Some(self.tr("问题", "Problems")),
            RightPanelTab::Logs => Some(self.tr("日志", "Logs")),
            _ => None,
        };
        let is_secondary_active = secondary_label.is_some();
        // Always keep the dropdown trigger labeled "More" so the current panel
        // name does not look like a standalone search button (#424).
        let trigger_text = self.tr("更多", "More");

        let problems_lbl = self.tr("问题", "Problems").to_string();
        let logs_lbl = self.tr("诊断日志", "Logs").to_string();
        let show_github_entry = self.gh.code_review_remote_available;
        let app = cx.entity().downgrade();

        Button::new("rp-more-tabs")
            .ghost()
            .xsmall()
            .h(px(26.))
            .px(px(8.))
            .rounded(px(6.))
            .selected(is_secondary_active)
            .tooltip(self.tr("更多工作区视图", "More workspace views"))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(3.))
                    .text_size(px(12.))
                    .text_color(if is_secondary_active {
                        rgb(colors.text_primary)
                    } else {
                        rgba(colors.foreground_subtle)
                    })
                    .child(trigger_text)
                    .child(Icon::new(Glyph::ChevronDown).size(px(11.))),
            )
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                let mut entries = vec![
                    (RightPanelTab::Worktrees, "Worktrees".to_string()),
                    (RightPanelTab::Problems, problems_lbl.clone()),
                    (RightPanelTab::Logs, logs_lbl.clone()),
                ];
                if show_github_entry {
                    entries.push((RightPanelTab::GitHub, "GitHub".to_string()));
                }
                for (tab, lbl) in entries {
                    let app_t = app.clone();
                    menu = menu.item(PopupMenuItem::new(lbl).checked(active_tab == tab).on_click(
                        move |_, _, cx| {
                            let _ = app_t.update(cx, |this, cx| {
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
                            });
                        },
                    ));
                }
                menu
            })
    }

    pub(super) fn side_pane_full_view_toggle_btn(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let full = self.overlay_ui.side_pane_full_view;
        icon_button(
            "toggle-side-pane-full-view",
            if full {
                self.tr("退出全宽专注视图", "Exit Side Pane Full View")
            } else {
                self.tr(
                    "全宽专注视图 (底部悬浮对话)",
                    "Side Pane Full View (floating composer)",
                )
            },
            if full {
                Glyph::Minimize2
            } else {
                Glyph::Maximize2
            },
        )
        .selected(full)
        .on_click(cx.listener(|this, _, _, cx| {
            this.overlay_ui.side_pane_full_view = !this.overlay_ui.side_pane_full_view;
            if this.overlay_ui.side_pane_full_view {
                this.overlay_ui.side_pane_float_minimized = false;
            }
            this.notify_review(cx);
            cx.notify();
        }))
    }
}
