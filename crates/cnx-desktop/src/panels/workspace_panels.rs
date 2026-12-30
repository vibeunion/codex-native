use super::*;

impl PiDesktopApp {
    pub(super) fn worktrees_panel(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id("worktrees-panel-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .child(self.tr("Git Worktree 控制台", "Git Worktrees")),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("wt-create-local-btn")
                                    .primary()
                                    .xsmall()
                                    .disabled(self.is_executing || self.ws_ops.worktree_loading)
                                    .child(self.tr("带本地改动新建", "New w/ Local Diff"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.create_worktree_with_local_changes_action(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("wt-advanced-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.ws_ops.worktree_advanced_open)
                                    .child(if self.ws_ops.worktree_advanced_open {
                                        self.tr("高级 ▴", "Advanced ▴")
                                    } else {
                                        self.tr("高级 ▾", "Advanced ▾")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ws_ops.worktree_advanced_open =
                                            !this.ws_ops.worktree_advanced_open;
                                        cx.notify();
                                    })),
                            )
                            .when(self.ws_ops.worktree_advanced_open, |row| {
                                row.child(
                                    Button::new("wt-setup-toggle-btn")
                                        .ghost()
                                        .xsmall()
                                        .selected(self.ws_ops.wt_setup_editor_open)
                                        .child(self.tr("Setup 脚本", "Setup Script"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_wt_setup_editor(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("wt-prune-btn")
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.ws_ops.worktree_loading)
                                        .child(self.tr("清理已合并", "Prune Merged"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prune_merged_worktrees_action(cx);
                                        })),
                                )
                                .child(
                                    Button::new("wt-prune-stale-btn")
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.ws_ops.worktree_loading)
                                        .child(self.tr("清理陈旧(7d)", "Prune Stale"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prune_stale_worktrees_action(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("wt-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.ws_ops.worktree_loading)
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_worktrees_panel(cx);
                                    })),
                            ),
                    ),
            )
            .when_some(self.ws_ops.detected_devcontainer.as_ref(), |col, spec| {
                let dc_name = spec.name.clone().unwrap_or_else(|| "DevContainer".into());
                let dc_src = spec
                    .image
                    .clone()
                    .or_else(|| spec.dockerfile.clone())
                    .unwrap_or_else(|| "devcontainer.json".into());
                let dc_busy = self.ws_ops.devcontainer_busy;
                let eff_remote = self.effective_direct_remote();
                let attached = eff_remote.enabled
                    && eff_remote.mode == cnx_runtime::DirectRemoteMode::DockerExec;
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if attached {
                            rgb(colors.link)
                        } else {
                            rgba(colors.card_border)
                        })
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
                                        .font_medium()
                                        .child(format!("DevContainer: {dc_name} ({dc_src})")),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("wt-dc-start")
                                                .primary()
                                                .xsmall()
                                                .disabled(dc_busy)
                                                .child(if attached {
                                                    self.tr("重新挂载", "Re-attach")
                                                } else {
                                                    self.tr("启动容器环境", "Start & Attach")
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.start_devcontainer_action(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("wt-dc-stop")
                                                .ghost()
                                                .xsmall()
                                                .disabled(dc_busy)
                                                .child(self.tr("停止", "Stop"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.stop_devcontainer_action(cx);
                                                })),
                                        ),
                                ),
                        ),
                )
            })
            .when(self.ws_ops.wt_setup_editor_open && self.ws_ops.worktree_advanced_open, |col| {
                col.child(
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
                                .text_size(px(11.))
                                .font_semibold()
                                .child(".codex/worktree-setup.sh"),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .child(Textarea::new(&self.ws_ops.wt_setup_script_input)),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(self.ws_ops.wt_setup_notice.clone()),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("wt-setup-save-btn")
                                                .outline()
                                                .xsmall()
                                                .child(self.tr("保存", "Save"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_wt_setup_script(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("wt-setup-test-btn")
                                                .primary()
                                                .xsmall()
                                                .child(self.tr("测试运行", "Test Run"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_run_wt_setup_script(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(div().h(px(1.)).bg(rgba(colors.card_border)))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_semibold()
                                .child(".codex/worktree.json (Env/Asset Hydrator)"),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .child(Textarea::new(&self.ws_ops.wt_hydrate_json_input)),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(self.ws_ops.wt_hydrate_json_notice.clone()),
                                )
                                .child(
                                    Button::new("wt-hydrate-save-btn")
                                        .outline()
                                        .xsmall()
                                        .flex_shrink_0()
                                        .child(self.tr("保存 worktree.json", "Save worktree.json"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_wt_hydrate_json_action(cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(!self.ws_ops.worktree_notice.is_empty(), |col| {
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .bg(rgba(colors.card_user_bg))
                        .text_size(px(11.))
                        .child(self.ws_ops.worktree_notice.clone()),
                )
            })
            .children(self.ws_ops.worktree_entries.iter().enumerate().map(|(idx, entry)| {
                let path = entry.path.clone();
                let path_rm = entry.path.clone();
                let path_ide = entry.path.clone();
                let branch = entry.branch.clone();
                let size_mb = (entry.disk_bytes as f64) / (1024.0 * 1024.0);
                let health = self.ws_ops.worktree_health.iter().find(|h| h.path == entry.path).cloned();
                let sync_badge = health.as_ref().and_then(|h| {
                    if entry.is_main {
                        None
                    } else if h.ahead_of_base > 0 || h.behind_base > 0 {
                        Some(format!("+{} / -{}", h.ahead_of_base, h.behind_base))
                    } else {
                        Some("synced".to_string())
                    }
                });
                let stale_badge = health.as_ref().and_then(|h| {
                    h.is_stale.then(|| match h.last_commit_age_days {
                        Some(d) => format!("stale ({d}d)"),
                        None => "stale".to_string(),
                    })
                });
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
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_semibold()
                                    .child(if entry.is_main {
                                        format!("Main ({})", entry.branch)
                                    } else {
                                        entry.branch.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when_some(sync_badge, |row, lbl| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(6.))
                                                .bg(rgba(colors.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .child(lbl),
                                        )
                                    })
                                    .when_some(stale_badge, |row, lbl| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(6.))
                                                .bg(rgba(colors.destructive_surface))
                                                .text_size(px(10.))
                                                .text_color(rgb(colors.workflow_error))
                                                .child(lbl),
                                        )
                                    })
                                    .when(entry.merged_into_base, |row| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(6.))
                                                .bg(rgba(colors.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgb(colors.accent_green))
                                                .child(self.tr("已合并", "Merged")),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgba(colors.foreground_subtle))
                            .truncate()
                            .child(format!(
                                "{} · dirty: {} · {:.1} MB",
                                entry.path.display(),
                                entry.dirty_files,
                                size_mb
                            )),
                    )
                    .child(self.render_worktree_lineage_row(entry, colors, cx))
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
                            .child(
                                Button::new(format!("wt-term-{idx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("开终端", "Shell"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.pty_manager.show_agent_logs = false;
                                        let _ = this.pty_manager.open_tab(&path);
                                        this.terminal_ui.terminal_visible = true;
                                        this.start_pty_poller(cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("wt-finder-{idx}"))
                                    .ghost()
                                    .xsmall()
                                    .child("IDE / Finder")
                                    .on_click(move |_, _, _| {
                                        if let Some(target) =
                                            crate::open_external::cached_available_targets().into_iter().next()
                                        {
                                            let _ = crate::open_external::open_workspace_in(
                                                target,
                                                &path_ide,
                                            );
                                        }
                                    }),
                            )
                            .when(!entry.is_main, |row| {
                                let base_ref = if self.review.active_branch.trim().is_empty() {
                                    "main".to_string()
                                } else {
                                    self.review.active_branch.clone()
                                };
                                let p_sync = path_rm.clone();
                                let b_sync = base_ref.clone();
                                let p_rebase = path_rm.clone();
                                let b_rebase = base_ref.clone();
                                let p_apply = path_rm.clone();
                                let br_apply = branch.clone();
                                let b_apply = base_ref.clone();
                                let p_squash = path_rm.clone();
                                let br_squash = branch.clone();
                                let b_squash = base_ref.clone();
                                let p_cmp = path_rm.clone();
                                let b_cmp = base_ref;
                                row.child(
                                    Button::new(format!("wt-compare-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.git_tools.worktree_compare_busy)
                                        .child(self.tr("对比", "Compare"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.compare_worktree_against_base_action(
                                                p_cmp.clone(),
                                                b_cmp.clone(),
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(format!("wt-sync-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.ws_ops.worktree_loading)
                                        .child(self.tr("同步主干", "Sync Base"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.sync_worktree_from_base_action(
                                                p_sync.clone(),
                                                b_sync.clone(),
                                                false,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(format!("wt-rebase-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.ws_ops.worktree_loading)
                                        .child("Rebase")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.rebase_worktree_panel_entry(
                                                p_rebase.clone(),
                                                b_rebase.clone(),
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(format!("wt-apply-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .child("Apply")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.merge_worktree_panel_entry(
                                                p_apply.clone(),
                                                br_apply.clone(),
                                                b_apply.clone(),
                                                cnx_runtime::worktree::WorktreeMergeStrategy::ApplyPatch,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(format!("wt-squash-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .child("Squash")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.merge_worktree_panel_entry(
                                                p_squash.clone(),
                                                br_squash.clone(),
                                                b_squash.clone(),
                                                cnx_runtime::worktree::WorktreeMergeStrategy::SquashCommit,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(format!("wt-rm-{idx}"))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("删除", "Remove"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.remove_worktree_panel_entry(
                                                path_rm.clone(),
                                                branch.clone(),
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    )
            }))
            .when_some(self.git_tools.worktree_compare_report.as_ref(), |col, rep| {
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(colors.link))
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
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.))
                                        .font_semibold()
                                        .child(format!(
                                            "{} vs {} (+{} / -{} · {} dirty)",
                                            rep.branch, rep.base_ref, rep.ahead, rep.behind, rep.dirty_count
                                        )),
                                )
                                .child(
                                    Button::new("wt-compare-ai-btn")
                                        .secondary()
                                        .xsmall()
                                        .disabled(self.is_executing)
                                        .child(self.tr("AI 审查合并", "AI Review"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ask_ai_review_worktree_compare_action(cx);
                                        })),
                                )
                                .child(
                                    Button::new("wt-compare-close-btn")
                                        .ghost()
                                        .xsmall()
                                        .child("×")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.git_tools.worktree_compare_report = None;
                                            this.notify_review(cx);
                                        })),
                                ),
                        )
                        .when(!rep.stat_summary.is_empty(), |box_el| {
                            box_el.child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(px(10.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(rep.stat_summary.clone()),
                            )
                        })
                        .child(
                            div()
                                .id("wt-compare-diff-scroll")
                                .max_h(px(180.))
                                .overflow_y_scroll()
                                .p(px(6.))
                                .rounded(px(6.))
                                .bg(rgb(colors.root_bg))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(10.))
                                .child(if rep.diff_preview.is_empty() {
                                    "(no branch diff vs base)".to_string()
                                } else {
                                    rep.diff_preview.clone()
                                }),
                        ),
                )
            })
            .into_any_element()
    }

    pub(super) fn problems_panel(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let filtered: Vec<(usize, &cnx_runtime::lsp::LspDiagnostic)> = self
            .ws_ops
            .problems_diagnostics
            .iter()
            .enumerate()
            .filter(|(_, d)| match self.ws_ops.problems_severity_filter {
                1 => d.severity.eq_ignore_ascii_case("error"),
                2 => d.severity.eq_ignore_ascii_case("warning"),
                _ => true,
            })
            .collect();

        div()
            .id("problems-panel-scroll")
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
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .child(self.tr("LSP 问题与编译诊断", "Workspace Problems (LSP)")),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
                            .child(
                                Button::new("problems-refresh-btn")
                                    .secondary()
                                    .xsmall()
                                    .disabled(self.ws_ops.problems_loading)
                                    .child(self.tr("刷新", "Refresh"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_problems_panel(cx);
                                    })),
                            )
                            .child(
                                Button::new("problems-fix-all-btn")
                                    .primary()
                                    .xsmall()
                                    .disabled(
                                        self.is_executing || self.ws_ops.problems_diagnostics.is_empty(),
                                    )
                                    .child(self.tr("AI 修复全部", "AI Fix All"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fix_all_problems_with_agent(cx);
                                    })),
                            ),
                    ),
            )
            .when_some(self.lsp_availability_notice(), |col, notice| {
                col.child(
                    div()
                        .p(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.card_user_bg))
                        .text_size(px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(notice),
                )
            })
            .child(
                div().h_flex().items_center().gap(px(4.)).children(
                    [
                        (0u8, self.tr("全部", "All")),
                        (1u8, self.tr("错误", "Errors")),
                        (2u8, self.tr("警告", "Warnings")),
                    ]
                    .into_iter()
                    .map(|(code, lbl)| {
                        Button::new(format!("prob-filter-{code}"))
                            .ghost()
                            .xsmall()
                            .selected(self.ws_ops.problems_severity_filter == code)
                            .child(lbl)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ws_ops.problems_severity_filter = code;
                                cx.notify();
                            }))
                    }),
                ),
            )
            .when_some(self.render_problems_hotspot_triage_bar(colors, cx), |col, bar| {
                col.child(bar)
            })
            .when(!self.ws_ops.problems_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.ws_ops.problems_notice.clone()),
                )
            })
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        Button::new("problems-more-tools-toggle-btn")
                            .ghost()
                            .xsmall()
                            .selected(self.ws_ops.problems_more_tools_open)
                            .child(self.tr(
                                "工程工具 (质量检查 / Flaky / Tasks)",
                                "Engineering Tools (Checks / Flaky / Tasks)",
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_problems_more_tools_action(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgba(colors.foreground_subtle))
                            .child(if self.ws_ops.problems_more_tools_open {
                                self.tr("收起", "Hide")
                            } else {
                                self.tr("按需展开", "Expand")
                            }),
                    ),
            )
            .when(self.ws_ops.problems_more_tools_open, |eng| {
                eng.child(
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
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_medium()
                                    .child(self.tr("质量检查器:", "Checks:")),
                            )
                            .children(self.dev_tools.quality_tools.iter().enumerate().map(|(qidx, tool)| {
                                let t_clone = tool.clone();
                                Button::new(format!("prob-qtool-{qidx}-{}", tool.id))
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.dev_tools.quality_run_busy)
                                    .child(tool.label.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_quality_tool_action(t_clone.clone(), cx);
                                    }))
                            }))
                            .child(
                                Button::new("prob-qtools-rescan")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("重扫工具", "Rescan"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_quality_tools_action(cx);
                                    })),
                            ),
                    )
                    .when_some(self.dev_tools.quality_last_result.as_ref(), |box_el, res| {
                        box_el.child(
                            div()
                                .v_flex()
                                .gap(px(3.))
                                .pt_1()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .font_semibold()
                                                .text_color(if res.success {
                                                    rgb(colors.accent_green)
                                                } else {
                                                    rgb(colors.workflow_error)
                                                })
                                                .child(format!(
                                                    "{} · exit {}",
                                                    res.tool_label, res.exit_code
                                                )),
                                        )
                                    .when(!res.success, |r| {
                                        r.child(
                                            Button::new("prob-qtool-ai-fix")
                                                .secondary()
                                                .xsmall()
                                                .disabled(self.is_executing)
                                                .child(self.tr("AI 修报错", "Fix with AI"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ask_ai_fix_quality_result_action(cx);
                                                })),
                                        )
                                    }),
                                )
                                .when(!self.dev_tools.quality_last_refs.is_empty(), |row_parent| {
                                    row_parent.child(
                                        div().h_flex().flex_wrap().gap(px(4.)).children(
                                            self.dev_tools.quality_last_refs.iter().enumerate().map(
                                                |(ridx, rf)| {
                                                    let p = rf.rel_path.clone();
                                                    let ln = rf.line;
                                                    Button::new(format!("prob-qref-{ridx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(rf.label.clone())
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.open_file_preview_at_line(
                                                                    p.clone(),
                                                                    ln,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                },
                                            ),
                                        ),
                                    )
                                })
                                .child(
                                    div()
                                        .id("quality-run-out-scroll")
                                        .max_h(px(150.))
                                        .overflow_y_scroll()
                                        .p(px(6.))
                                        .rounded(px(6.))
                                        .bg(rgb(colors.root_bg))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(10.))
                                        .child(self.dev_tools.quality_last_output.clone()),
                                ),
                        )
                    }),
            )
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
                                Button::new("flaky-runner-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.dev_tools.flaky_runner_open)
                                    .child(self.tr("Flaky / 重复压测", "Flaky Repeat Runner"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dev_tools.flaky_runner_open = !this.dev_tools.flaky_runner_open;
                                        this.notify_review(cx);
                                    })),
                            )
                            .when_some(self.dev_tools.flaky_report.as_ref(), |r, rep| {
                                r.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(if rep.failed == 0 {
                                            rgb(colors.accent_green)
                                        } else {
                                            rgb(colors.workflow_error)
                                        })
                                        .child(format!(
                                            "{}/{} ok · min/avg/max {} / {} / {}ms",
                                            rep.passed,
                                            rep.total_runs,
                                            rep.min_ms,
                                            rep.avg_ms,
                                            rep.max_ms
                                        )),
                                )
                            }),
                    )
                    .when(self.dev_tools.flaky_runner_open, |col| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .when_some(self.dev_tools.flaky_cmd_input.as_ref(), |r, inp| {
                                    r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                })
                                .children([3usize, 5, 10].into_iter().map(|n| {
                                    Button::new(format!("flaky-run-{n}x"))
                                        .secondary()
                                        .xsmall()
                                        .disabled(self.dev_tools.flaky_busy)
                                        .child(format!("{n}x"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.run_flaky_repeat_action(n, cx);
                                        }))
                                })),
                        )
                        .when_some(
                            self.dev_tools.flaky_report.as_ref(),
                            |box_el, rep| {
                                box_el
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .gap(px(4.))
                                            .children(rep.iterations.iter().map(|it| {
                                                div()
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(rgba(if it.exit_code == 0 {
                                                        (colors.accent_green << 8) | 0x22
                                                    } else {
                                                        colors.destructive_surface
                                                    }))
                                                    .text_size(px(10.))
                                                    .text_color(if it.exit_code == 0 {
                                                        rgb(colors.accent_green)
                                                    } else {
                                                        rgb(colors.workflow_error)
                                                    })
                                                    .child(format!(
                                                        "#{} {} · {}ms",
                                                        it.run_index,
                                                        if it.exit_code == 0 {
                                                            "OK"
                                                        } else {
                                                            "FAIL"
                                                        },
                                                        it.duration_ms
                                                    ))
                                            }))
                                            .when(rep.failed > 0, |r| {
                                                r.child(
                                                    Button::new("flaky-ai-fix-btn")
                                                        .primary()
                                                        .xsmall()
                                                        .disabled(self.is_executing)
                                                        .child(self.tr(
                                                            "AI 排查偶发失败",
                                                            "Fix Flaky with AI",
                                                        ))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.ask_ai_fix_flaky_report_action(cx);
                                                        })),
                                                )
                                            }),
                                    )
                                    .when(!self.dev_tools.flaky_failure_output.is_empty(), |b| {
                                        b.when(!self.dev_tools.flaky_failure_refs.is_empty(), |b2| {
                                            b2.child(
                                                div().h_flex().flex_wrap().gap(px(4.)).children(
                                                    self.dev_tools.flaky_failure_refs.iter().enumerate().map(
                                                        |(ridx, rf)| {
                                                            let p = rf.rel_path.clone();
                                                            let ln = rf.line;
                                                            Button::new(format!("flaky-fref-{ridx}"))
                                                                .ghost()
                                                                .xsmall()
                                                                .child(rf.label.clone())
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.open_file_preview_at_line(
                                                                            p.clone(),
                                                                            ln,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                        },
                                                    ),
                                                ),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("flaky-fail-out-scroll")
                                                .max_h(px(120.))
                                                .overflow_y_scroll()
                                                .p(px(6.))
                                                .rounded(px(6.))
                                                .bg(rgb(colors.root_bg))
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_size(px(10.))
                                                .child(self.dev_tools.flaky_failure_output.clone()),
                                        )
                                    })
                            },
                        )
                    }),
            )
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
                                Button::new("ws-tasks-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.dev_tools.workspace_tasks_open)
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("项目任务 (Make/Just/Task/Cargo/NPM)", "Workspace Tasks"),
                                        self.dev_tools.workspace_tasks.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dev_tools.workspace_tasks_open = !this.dev_tools.workspace_tasks_open;
                                        this.notify_review(cx);
                                    })),
                            )
                            .child(
                                Button::new("ws-tasks-rescan-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("重扫", "Rescan"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dev_tools.workspace_tasks_open = true;
                                        this.refresh_workspace_tasks_action(cx);
                                    })),
                            ),
                    )
                    .when(self.dev_tools.workspace_tasks_open, |col| {
                        let tq_raw = self
                            .dev_tools.workspace_task_filter_input
                            .as_ref()
                            .map(|i| i.read(cx).value().to_string())
                            .unwrap_or_default();
                        let tq_trimmed = tq_raw.trim();
                        let tq = (!tq_trimmed.is_empty()).then(|| tq_trimmed.to_lowercase());
                        let matched: Vec<&file_browser::WorkspaceTaskItem> = self
                            .dev_tools.workspace_tasks
                            .iter()
                            .filter(|t| {
                                tq.as_deref().is_none_or(|needle| {
                                    cnx_protocol::util::contains_ignore_case(&t.name, needle)
                                        || cnx_protocol::util::contains_ignore_case(
                                            &t.command, needle,
                                        )
                                })
                            })
                            .take(40)
                            .collect();
                        col.when_some(self.dev_tools.workspace_task_filter_input.as_ref(), |c, inp| {
                            c.child(Input::new(inp).h(px(24.)))
                        })
                            .child(
                                div()
                                    .id("workspace-tasks-scroll")
                                    .max_h(px(140.))
                                    .overflow_y_scroll()
                                    .v_flex()
                                    .gap(px(3.))
                                    .children(matched.into_iter().enumerate().map(|(tidx, t)| {
                                        let c1 = t.command.clone();
                                        let c2 = t.command.clone();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgba(colors.card_user_bg))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(10.5))
                                                    .child(format!(
                                                        "[{}] {} · {}",
                                                        t.source, t.name, t.command
                                                    )),
                                            )
                                            .child(
                                                Button::new(format!("ws-task-run-{tidx}"))
                                                    .secondary()
                                                    .xsmall()
                                                    .disabled(self.dev_tools.workspace_task_busy)
                                                    .child("▶")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.run_workspace_task_action(
                                                            c1.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("ws-task-pty-{tidx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child("PTY")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.send_workspace_task_to_pty_action(
                                                            c2.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                    })),
                            )
                            .when_some(self.dev_tools.workspace_task_last_result.as_ref(), |b, (cmd, code, _out)| {
                                let code = *code;
                                b.child(
                                    div()
                                        .v_flex()
                                        .gap(px(3.))
                                        .p(px(6.))
                                        .rounded(px(6.))
                                        .bg(rgb(colors.root_bg))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .text_color(if code == 0 {
                                                            rgb(colors.accent_green)
                                                        } else {
                                                            rgb(colors.workflow_error)
                                                        })
                                                        .child(format!("exit {code} · {cmd}")),
                                                )
                                                .when(code != 0, |r| {
                                                    r.child(
                                                        Button::new("ws-task-ai-fix-btn")
                                                            .secondary()
                                                            .xsmall()
                                                            .disabled(self.is_executing)
                                                            .child(self.tr("AI 排查", "Fix with AI"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.ask_ai_fix_workspace_task_action(cx);
                                                            })),
                                                    )
                                                }),
                                        )
                                        .when(!self.dev_tools.workspace_task_last_refs.is_empty(), |b2| {
                                            b2.child(
                                                div().h_flex().flex_wrap().gap(px(4.)).children(
                                                    self.dev_tools.workspace_task_last_refs.iter().enumerate().map(|(ridx, rf)| {
                                                        let p = rf.rel_path.clone();
                                                        let ln = rf.line;
                                                        Button::new(format!("ws-task-ref-{ridx}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .child(rf.label.clone())
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.open_file_preview_at_line(
                                                                        p.clone(),
                                                                        ln,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                    }),
                                                ),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("workspace-task-out-scroll")
                                                .max_h(px(110.))
                                                .overflow_y_scroll()
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_size(px(10.))
                                                .child(self.dev_tools.workspace_task_last_output.clone()),
                                        ),
                                )
                            })
                    }),
                )
            })
            .when(filtered.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.tr(
                            "当前无匹配的 LSP 诊断问题。",
                            "No matching LSP diagnostics reported.",
                        )),
                )
            })
            .children(filtered.into_iter().take(80).map(|(idx, d)| {
                let is_err = d.severity.eq_ignore_ascii_case("error");
                let sev_color = if is_err {
                    colors.workflow_error
                } else {
                    colors.workflow_active
                };
                let fpath = d.file.clone();
                let fline = (d.line > 0).then_some(d.line as usize);
                div()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .v_flex()
                    .gap(px(3.))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .text_color(rgb(sev_color))
                                    .child(format!(
                                        "[{}] {}:{}:{}",
                                        d.severity, d.file, d.line, d.col
                                    )),
                            )
                            .child(
                                Button::new(format!("prob-jump-{idx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("定位", "Open"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_file_preview_with_line(fpath.clone(), fline, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(colors.text_primary))
                            .child(d.message.clone()),
                    )
            }))
            .into_any_element()
    }

    pub(super) fn checkpoints_panel(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rewinds: Vec<&_> = self
            .task_states
            .get(&self.session.id)
            .map(|s| s.rewind_records.values().collect())
            .unwrap_or_default();
        rewinds.sort_by(|a, b| a.turn_id.cmp(&b.turn_id));

        div()
            .id("checkpoints-panel-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .child(
                div()
                    .text_size(self.ui_text(13.))
                    .font_semibold()
                    .child(self.tr("按文件粒度 Checkpoint 时间线", "Per-File Checkpoints")),
            )
            .when(rewinds.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.tr(
                            "当前会话暂无文件修改快照",
                            "No file checkpoints captured in this session yet",
                        )),
                )
            })
            .children(rewinds.into_iter().rev().map(|rec| {
                let turn_id = rec.turn_id.clone();
                let turn_for_whole = rec.turn_id.clone();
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
                            .child(div().text_size(px(12.)).font_medium().child(format!(
                                "Turn {} ({} file(s)){}",
                                rec.turn_id.chars().take(8).collect::<String>(),
                                rec.files.len(),
                                if rec.rewound { " · rewound" } else { "" }
                            )))
                            .when(!rec.rewound, |row| {
                                let turn_for_chat = turn_for_whole.clone();
                                row.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            Button::new(format!("cp-all-{}", turn_for_whole))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("仅回滚文件", "Rewind Files"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.rewind_turn_files(&turn_for_whole, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("cp-chat-{}", turn_for_chat))
                                                .secondary()
                                                .xsmall()
                                                .child(
                                                    self.tr("代码+对话回溯", "Rewind Code + Chat"),
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.rewind_code_and_chat_to_turn(
                                                            &turn_for_chat,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        ),
                                )
                            }),
                    )
                    .children(rec.files.iter().map(|file| {
                        let f_prev = file.path.clone();
                        let t_prev = turn_id.clone();
                        let f_rw = file.path.clone();
                        let t_rw = turn_id.clone();
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(4.))
                            .child(
                                Button::new(format!("cp-prev-{turn_id}-{}", file.path))
                                    .ghost()
                                    .xsmall()
                                    .flex_1()
                                    .justify_start()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.))
                                            .child(file.path.clone()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.preview_checkpoint_file(
                                            t_prev.clone(),
                                            f_prev.clone(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new(format!("cp-restore-{turn_id}-{}", f_rw))
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("还原此文件", "Restore File"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.rewind_checkpoint_single_file_action(
                                            t_rw.clone(),
                                            f_rw.clone(),
                                            cx,
                                        );
                                    })),
                            )
                    }))
            }))
            .when(!self.ws_ops.checkpoint_diff_preview.is_empty(), |col| {
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.root_bg))
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(11.))
                        .child(gpui_kit::base::SelectableText::new(
                            "checkpoint-diff-preview",
                            self.ws_ops.checkpoint_diff_preview.clone(),
                        )),
                )
            })
            .into_any_element()
    }
}
