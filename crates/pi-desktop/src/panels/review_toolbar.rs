use super::*;

impl PiDesktopApp {
    pub(super) fn review_diff_content(
        &self,
        files: &[&str],
        state: ReviewPanelState,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let content = div()
            .v_flex()
            .flex_1()
            .min_h_0()
            .h_full()
            .min_w_0()
            .p_3()
            .gap_3()
            .child(
                div().h_flex().w_full().flex_wrap().gap_1().children(
                    [
                        (review::ReviewMode::Unstaged, self.tr("未暂存", "Unstaged")),
                        (review::ReviewMode::Staged, self.tr("已暂存", "Staged")),
                        (
                            review::ReviewMode::Untracked,
                            self.tr("未跟踪", "Untracked"),
                        ),
                        (review::ReviewMode::Branch, self.tr("分支全量", "Branch")),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (mode, label))| {
                        action(format!("review-mode-{index}"), label, Glyph::File)
                            .selected(self.review.mode == mode)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.review.mode = mode;
                                this.review.selected = None;
                                this.refresh_review(cx);
                            }))
                    }),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .mt(px(4.))
                        .child(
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
                            Button::new("review-prev-hunk-btn")
                                .ghost()
                                .xsmall()
                                .child("↑ Hunk")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step_review_hunk(-1, cx);
                                })),
                        )
                        .child(
                            Button::new("review-next-hunk-btn")
                                .ghost()
                                .xsmall()
                                .child("↓ Hunk")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step_review_hunk(1, cx);
                                })),
                        ),
                ),
            )
            .when(self.review.mode == review::ReviewMode::Branch, |col| {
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
                let msg_refs: Vec<&pi_agent_core::Message> = self.session.messages.iter().collect();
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
                                            .child("Continue")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.rebase_continue_or_abort_action(false, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("review-rebase-abort-btn")
                                            .danger()
                                            .xsmall()
                                            .disabled(busy)
                                            .child("Abort")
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
                                                .child("All Ours")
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
                                                .child("All Theirs")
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
                                                        .child("Ours")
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
                                                        .child("Theirs")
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
                                                        .child("Both")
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
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(format!(
                                            "{} · ✓{} ✗{} ⏳{}",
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
        self.append_review_diff_workspace_pane(content, files, state, colors, cx)
    }
}
