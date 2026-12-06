use super::*;

impl PiDesktopApp {
    pub(super) fn append_review_git_advanced_tools(
        &self,
        box_col: Div,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.review_ui.review_action_busy;
        box_col
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(
                                Button::new("review-force-lease-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.git_tools.confirm_force_lease_push)
                                    .disabled(self.review_ui.review_action_busy)
                                    .tooltip(self.tr(
                                        "安全覆盖远程分支 (--force-with-lease，自动拦截主干)",
                                        "Safe force push (--force-with-lease, protected branches blocked)",
                                    ))
                                    .child(if self.git_tools.confirm_force_lease_push {
                                        self.tr("确认 Force-Lease?", "Confirm Lease?")
                                    } else {
                                        "Force-Lease"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.force_lease_push_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("review-codeowners-btn")
                                    .ghost()
                                    .xsmall()
                                    .tooltip(self.tr(
                                        "读取 .github/CODEOWNERS 匹配当前改动评审人",
                                        "Match .github/CODEOWNERS reviewers for changed files",
                                    ))
                                    .child("CODEOWNERS")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.apply_codeowners_to_pr_reviewers_action(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("projects-status-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.git_tools.projects_status_open)
                                    .disabled(self.git_tools.projects_status_busy)
                                    .child(self.tr("多项目状态", "Projects"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.git_tools.projects_status_open = !this.git_tools.projects_status_open;
                                        if this.git_tools.projects_status_open {
                                            this.refresh_projects_git_status_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            ),
                    )
                    .child(
                    div()
                        .id("review-git-tools-scroll")
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.card_user_bg))
                        .v_flex()
                        .gap(px(6.))
                        .max_h(px(210.))
                        .overflow_y_scroll()
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(div().flex_1().child(Input::new(&self.review_ui.stash_msg_input).h(px(26.))))
                                .child(
                                    Button::new("stash-push-btn")
                                        .secondary()
                                        .xsmall()
                                        .disabled(busy)
                                        .child("Stash")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.stash_push_action(window, cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&self.review_ui.review_patch_path_input).h(px(26.))),
                                )
                                .child(
                                    Button::new("review-export-patch-btn")
                                        .ghost()
                                        .xsmall()
                                        .disabled(busy)
                                        .child(self.tr("导出 .patch", "Export .patch"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.export_review_patch_action(cx);
                                        })),
                                )
                                .child(
                                    Button::new("review-check-patch-btn")
                                        .ghost()
                                        .xsmall()
                                        .disabled(busy)
                                        .child(self.tr("预检", "Check"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.apply_review_patch_action(true, cx);
                                        })),
                                )
                                .child(
                                    Button::new("review-apply-patch-btn")
                                        .secondary()
                                        .xsmall()
                                        .disabled(busy)
                                        .child(self.tr("应用 .patch", "Apply .patch"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.apply_review_patch_action(false, cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&self.review_ui.review_new_branch_input).h(px(26.))),
                                )
                                .child(
                                    Button::new("review-new-branch-btn")
                                        .secondary()
                                        .xsmall()
                                        .disabled(busy)
                                        .child(self.tr("新建分支", "New Branch"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.create_review_branch_action(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("review-prune-branches-btn")
                                        .ghost()
                                        .xsmall()
                                        .disabled(busy)
                                        .child(self.tr("清理已合并分支", "Prune Merged"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prune_merged_branches_action(cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&self.review_ui.review_rename_branch_input).h(px(26.))),
                                )
                                .child(
                                    Button::new("review-rename-branch-btn")
                                        .ghost()
                                        .xsmall()
                                        .disabled(busy)
                                        .child(self.tr("重命名分支", "Rename"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.rename_current_branch_action(window, cx);
                                        })),
                                ),
                        )
                        .when(!self.review.branches.is_empty(), |box_col| {
                            let cur_br = self.review.active_branch.clone();
                            box_col.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(
                                        self.review
                                            .branches
                                            .iter()
                                            .filter(|b| b.as_str() != cur_br.as_str())
                                            .take(6)
                                            .map(|br| {
                                                let rb_target = br.clone();
                                                let del_target = br.clone();
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(2.))
                                                    .px(px(4.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(rgb(colors.card_bg))
                                                    .child(div().text_size(px(10.)).child(br.clone()))
                                                    .child(
                                                        Button::new(format!("br-rebase-{br}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .disabled(busy)
                                                            .child("Rebase")
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.rebase_onto_branch_action(
                                                                    rb_target.clone(),
                                                                    cx,
                                                                );
                                                            })),
                                                    )
                                                    .child(
                                                        Button::new(format!("br-del-{br}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .disabled(busy)
                                                            .child("×")
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.delete_local_branch_action(
                                                                    del_target.clone(),
                                                                    false,
                                                                    cx,
                                                                );
                                                            })),
                                                    )
                                            }),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .when_some(self.review_ui.review_new_tag_input.as_ref(), |r, inp| {
                                    r.child(div().flex_1().child(Input::new(inp).h(px(26.))))
                                })
                                .child(
                                    Button::new("review-create-tag-btn")
                                        .secondary()
                                        .xsmall()
                                        .disabled(busy)
                                        .child(self.tr("创建 Tag", "Create Tag"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.create_review_tag_action(window, cx);
                                        })),
                                ),
                        )
                        .when(!self.review.tags.is_empty(), |col| {
                            col.children(self.review.tags.iter().take(5).enumerate().map(
                                |(tidx, tag)| {
                                    let push_name = tag.name.clone();
                                    let del_name = tag.name.clone();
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
                                                .child(format!(
                                                    "{} ({}) {}",
                                                    tag.name, tag.commit, tag.message
                                                )),
                                        )
                                        .child(
                                            Button::new(format!("tag-push-{tidx}"))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child("Push")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.push_review_tag_action(
                                                        push_name.clone(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("tag-del-{tidx}"))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child(self.tr("删", "Del"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_review_tag_action(
                                                        del_name.clone(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                },
                            ))
                        })
                        .when(!self.review.submodules.is_empty(), |col| {
                            col.child(
                                div()
                                    .v_flex()
                                    .gap(px(4.))
                                    .pt(px(4.))
                                    .border_t_1()
                                    .border_color(rgba(colors.card_border))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_semibold()
                                                    .child(format!(
                                                        "Submodules ({})",
                                                        self.review.submodules.len()
                                                    )),
                                            )
                                            .child(
                                                Button::new("review-sync-submodules-btn")
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(busy)
                                                    .child(self.tr("同步 Submodules", "Sync Submodules"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.sync_git_submodules_action(cx);
                                                    })),
                                            ),
                                    )
                                    .children(self.review.submodules.iter().take(6).map(|sub| {
                                        let state_badge = match sub.status {
                                            '-' => "uninit",
                                            '+' => "modified",
                                            'U' => "conflict",
                                            _ => "clean",
                                        };
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(10.5))
                                                    .child(format!("{} · {}", sub.path, sub.describe)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(rgba(colors.foreground_subtle))
                                                    .child(state_badge),
                                            )
                                    })),
                            )
                        })
                        .when(!self.review.stashes.is_empty(), |col| {
                            col.children(self.review.stashes.iter().take(4).map(|st| {
                                let show_ref = st.reference.clone();
                                let apply_ref = st.reference.clone();
                                let pop_ref = st.reference.clone();
                                let drop_ref = st.reference.clone();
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
                                            .child(format!("{}: {}", st.reference, st.message)),
                                    )
                                    .child(
                                        Button::new(format!("stash-diff-{}", st.reference))
                                            .ghost()
                                            .xsmall()
                                            .disabled(busy)
                                            .child("Diff")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.preview_stash_diff_action(show_ref.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("stash-apply-{}", st.reference))
                                            .ghost()
                                            .xsmall()
                                            .disabled(busy)
                                            .child("Apply")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.stash_apply_action(apply_ref.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("stash-pop-{}", st.reference))
                                            .ghost()
                                            .xsmall()
                                            .disabled(busy)
                                            .child("Pop")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.stash_pop_action(pop_ref.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("stash-drop-{}", st.reference))
                                            .ghost()
                                            .xsmall()
                                            .disabled(busy)
                                            .child("Drop")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.stash_drop_action(drop_ref.clone(), cx);
                                            })),
                                    )
                            }))
                        })
                        .when(self.git_tools.projects_status_open, |col| {
                            col.child(
                                div()
                                    .p_2()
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
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_semibold()
                                                    .child(format!(
                                                        "{} ({})",
                                                        self.tr("多工作区 Git 状态矩阵", "Multi-Project Git Matrix"),
                                                        self.git_tools.projects_status_rows.len()
                                                    )),
                                            )
                                            .child(
                                                Button::new("projects-status-refresh-btn")
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(self.git_tools.projects_status_busy)
                                                    .child(self.tr("刷新", "Refresh"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.refresh_projects_git_status_action(cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("projects-status-scroll")
                                            .max_h(px(140.))
                                            .overflow_y_scroll()
                                            .v_flex()
                                            .gap(px(2.))
                                            .children(self.git_tools.projects_status_rows.iter().enumerate().map(|(pidx, st)| {
                                                let sw_path = st.path.clone();
                                                let active = st.path == self.active_workspace_dir();
                                                let info_str = if st.is_git_repo {
                                                    format!(
                                                        "{} · {} dirty{}{}",
                                                        st.branch,
                                                        st.dirty_count,
                                                        if st.ahead > 0 { format!(" ↑{}", st.ahead) } else { String::new() },
                                                        if st.behind > 0 { format!(" ↓{}", st.behind) } else { String::new() }
                                                    )
                                                } else {
                                                    "non-git".into()
                                                };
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
                                                        Button::new(format!("proj-stat-open-{pidx}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .selected(active)
                                                            .child(st.name.clone())
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                this.select_project(Some(sw_path.clone()), window, cx);
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.))
                                                            .text_color(if st.dirty_count > 0 {
                                                                rgb(colors.workflow_active)
                                                            } else {
                                                                rgba(colors.foreground_subtle)
                                                            })
                                                            .child(info_str),
                                                    )
                                            })),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(4.))
                                .children(
                                    [
                                        (0u8, self.tr("提交", "Commits")),
                                        (1u8, self.tr("分支图", "Graph")),
                                        (2u8, "Reflog"),
                                        (3u8, "Remotes"),
                                        (4u8, self.tr("考古搜索", "Search")),
                                        (5u8, self.tr("对比", "Compare")),
                                        (6u8, "Bisect"),
                                    ]
                                    .into_iter()
                                    .map(|(idx, lbl)| {
                                        Button::new(format!("git-hist-tab-{idx}"))
                                            .ghost()
                                            .xsmall()
                                            .selected(self.git_tools.git_history_subtab == idx)
                                            .child(lbl)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.select_git_history_subtab(idx, cx);
                                            }))
                                    }),
                                )
                                .child(
                                    Button::new("git-identity-toggle-btn")
                                        .ghost()
                                        .xsmall()
                                        .selected(self.git_tools.git_identity_open)
                                        .child(self.tr("身份与签名", "Identity"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.git_tools.git_identity_open = !this.git_tools.git_identity_open;
                                            if this.git_tools.git_identity_open {
                                                this.refresh_git_identity_action(window, cx);
                                            } else {
                                                this.notify_review(cx);
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("git-bloat-toggle-btn")
                                        .ghost()
                                        .xsmall()
                                        .selected(self.git_tools.git_bloat_open)
                                        .child(self.tr("大文件体检", "Bloat Scan"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.git_tools.git_bloat_open = !this.git_tools.git_bloat_open;
                                            if this.git_tools.git_bloat_open && this.git_tools.git_large_blobs.is_empty() {
                                                this.scan_git_bloat_action(cx);
                                            } else {
                                                this.notify_review(cx);
                                            }
                                        })),
                                ),
                        )
                        .when(self.git_tools.git_bloat_open, |col| {
                            col.child(
                                div()
                                    .p_2()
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
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .font_semibold()
                                                    .child(format!(
                                                        "{} ({})",
                                                        self.tr("历史大 Blob Top 20", "Largest Repo Blobs"),
                                                        self.git_tools.git_large_blobs.len()
                                                    )),
                                            )
                                            .child(
                                                Button::new("git-bloat-rescan-btn")
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(self.git_tools.git_bloat_busy)
                                                    .child(self.tr("扫描", "Scan"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.scan_git_bloat_action(cx);
                                                    })),
                                            ),
                                    )
                                    .when(!self.git_tools.git_staged_large_files.is_empty(), |box_col| {
                                        box_col.children(
                                            self.git_tools.git_staged_large_files.iter().enumerate().map(
                                                |(sidx, (spath, sbytes))| {
                                                    let p_unstage = spath.clone();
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
                                                                .text_size(px(10.))
                                                                .text_color(rgb(colors.workflow_error))
                                                                .child(format!(
                                                                    "Staged >500KB: {} ({} KB)",
                                                                    spath,
                                                                    sbytes / 1024
                                                                )),
                                                        )
                                                        .child(
                                                            Button::new(format!("git-bloat-unstage-{sidx}"))
                                                                .ghost()
                                                                .xsmall()
                                                                .child("Unstage")
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.unstage_large_file_action(
                                                                        p_unstage.clone(),
                                                                        cx,
                                                                    );
                                                                })),
                                                        )
                                                },
                                            ),
                                        )
                                    })
                                    .when(!self.git_tools.git_large_blobs.is_empty(), |box_col| {
                                        box_col.child(
                                            div()
                                                .id("git-bloat-scroll")
                                                .max_h(px(160.))
                                                .overflow_y_scroll()
                                                .v_flex()
                                                .gap(px(2.))
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_size(px(10.))
                                                .children(self.git_tools.git_large_blobs.iter().map(|b| {
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .child(
                                                            div()
                                                                .text_color(rgba(colors.foreground_subtle))
                                                                .child(format!(
                                                                    "{} {:>6} KB",
                                                                    b.oid_short,
                                                                    b.size_bytes.div_ceil(1024)
                                                                )),
                                                        )
                                                        .child(div().flex_1().min_w_0().truncate().child(b.path.clone()))
                                                })),
                                        )
                                    }),
                            )
                        })
                        .when(self.git_tools.git_identity_open, |col| {
                            let cfg = self.git_tools.git_identity_config.as_ref();
                            let eff_summary = cfg
                                .map(|c| {
                                    let sign_lbl = if c.gpg_sign {
                                        format!(
                                            "Signed ({})",
                                            if c.gpg_format.is_empty() { "gpg" } else { &c.gpg_format }
                                        )
                                    } else {
                                        "Unsigned".into()
                                    };
                                    format!(
                                        "{} <{}> · {} · local={}",
                                        if c.effective_name.is_empty() { "?" } else { &c.effective_name },
                                        if c.effective_email.is_empty() { "?" } else { &c.effective_email },
                                        sign_lbl,
                                        if c.local_email.is_empty() { "inherited" } else { &c.local_email }
                                    )
                                })
                                .unwrap_or_else(|| "Loading git identity...".into());
                            col.child(
                                div()
                                    .p_2()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(colors.card_border))
                                    .bg(rgb(colors.card_bg))
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(eff_summary),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .gap(px(4.))
                                            .when_some(self.git_tools.git_identity_name_input.as_ref(), |r, inp| {
                                                r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                            })
                                            .when_some(self.git_tools.git_identity_email_input.as_ref(), |r, inp| {
                                                r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                            })
                                            .child(
                                                Button::new("git-identity-gpg-toggle")
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(self.git_tools.git_identity_gpgsign)
                                                    .child(if self.git_tools.git_identity_gpgsign {
                                                        self.tr("签名:开", "Sign:On")
                                                    } else {
                                                        self.tr("签名:关", "Sign:Off")
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.git_tools.git_identity_gpgsign = !this.git_tools.git_identity_gpgsign;
                                                        this.notify_review(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("git-identity-save-btn")
                                                    .primary()
                                                    .xsmall()
                                                    .disabled(self.git_tools.git_identity_busy)
                                                    .child(self.tr("保存 --local", "Save"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.save_local_git_identity_action(cx);
                                                    })),
                                            ),
                                    ),
                            )
                        })
                        .when(
                            self.git_tools.git_history_subtab == 0 && !self.review.recent_commits.is_empty(),
                            |col| {
                                col.children(self.review.recent_commits.iter().take(5).map(|cm| {
                                    let diff_hash = cm.hash.clone();
                                    let copy_hash = cm.hash.clone();
                                    let ai_hash = cm.hash.clone();
                                    let fixup_hash = cm.hash.clone();
                                    let rev_hash = cm.hash.clone();
                                    let cp_hash = cm.hash.clone();
                                    let sig_opt = review::commit_sig_badge(&cm.sig_status);
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(3.))
                                        .when_some(sig_opt, |row, badge| {
                                            let b_color = match badge {
                                                "✓" => colors.accent_green,
                                                "✗" => colors.workflow_error,
                                                _ => colors.workflow_active,
                                            };
                                            row.child(
                                                div()
                                                    .text_size(px(10.))
                                                    .font_semibold()
                                                    .text_color(rgb(b_color))
                                                    .child(badge),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .child(format!("{} {}", cm.short_hash, cm.subject)),
                                        )
                                        .child(
                                            Button::new(format!("cm-diff-{}", cm.short_hash))
                                                .ghost()
                                                .xsmall()
                                                .selected(
                                                    self.git_tools.commit_diff_preview
                                                        .as_ref()
                                                        .is_some_and(|d| d.hash == cm.hash),
                                                )
                                                .disabled(self.git_tools.commit_diff_loading)
                                                .child("Diff")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.inspect_commit_diff_action(diff_hash.clone(), cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("cm-sha-{}", cm.short_hash))
                                                .ghost()
                                                .xsmall()
                                                .tooltip(self.tr("复制完整 SHA", "Copy Full SHA"))
                                                .child("SHA")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                        copy_hash.clone(),
                                                    ));
                                                    this.status_message = this
                                                        .tr("已复制 Commit SHA", "Copied commit SHA")
                                                        .into();
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("cm-ai-{}", cm.short_hash))
                                                .ghost()
                                                .xsmall()
                                                .tooltip(self.tr("用 AI 解释此次提交", "Explain Commit with AI"))
                                                .child("AI")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.explain_commit_with_ai_action(
                                                        ai_hash.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("cm-rev-{}", cm.short_hash))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child("Revert")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.revert_commit_action(rev_hash.clone(), cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("cm-cp-{}", cm.short_hash))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .child("Pick")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.cherry_pick_commit_action(cp_hash.clone(), cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("cm-fixup-{}", cm.short_hash))
                                                .ghost()
                                                .xsmall()
                                                .disabled(busy)
                                                .tooltip(self.tr("把已暂存改动提交为 fixup!", "Commit staged as --fixup"))
                                                .child("Fixup")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.commit_fixup_staged_action(fixup_hash.clone(), cx);
                                                })),
                                        )
                                }))
                                .child(
                                    div()
                                        .pt_1()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .when_some(self.git_tools.git_squash_count_input.as_ref(), |r, inp| {
                                            r.child(div().w(px(58.)).child(Input::new(inp).h(px(24.))))
                                        })
                                        .when_some(self.git_tools.git_squash_msg_input.as_ref(), |r, inp| {
                                            r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                        })
                                        .child(
                                            Button::new("git-squash-recent-btn")
                                                .secondary()
                                                .xsmall()
                                                .disabled(busy)
                                                .child(self.tr("合并 N 提交", "Squash N"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.squash_recent_commits_action(window, cx);
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .when_some(self.git_tools.git_autosquash_base_input.as_ref(), |r, inp| {
                                            r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                        })
                                        .child(
                                            Button::new("git-autosquash-btn")
                                                .secondary()
                                                .xsmall()
                                                .disabled(busy)
                                                .child("Autosquash")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.rebase_autosquash_action(cx);
                                                })),
                                        ),
                                )
                            },
                        )
                        .when(self.git_tools.git_history_subtab == 3, |col| {
                            col.child(
                                div()
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .when_some(self.git_tools.git_remote_name_input.as_ref(), |r, inp| {
                                                r.child(div().w(px(86.)).child(Input::new(inp).h(px(24.))))
                                            })
                                            .when_some(self.git_tools.git_remote_url_input.as_ref(), |r, inp| {
                                                r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                            })
                                            .child(
                                                Button::new("git-remote-save-btn")
                                                    .primary()
                                                    .xsmall()
                                                    .disabled(busy)
                                                    .child(self.tr("保存", "Save"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.save_git_remote_action(window, cx);
                                                    })),
                                            ),
                                    )
                                    .children(self.git_tools.git_remotes.iter().map(|rm| {
                                        let rm_prune = rm.name.clone();
                                        let rm_del = rm.name.clone();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .px(px(4.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgba(colors.card_user_bg))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(10.5))
                                                    .child(format!("{} -> {}", rm.name, rm.fetch_url)),
                                            )
                                            .child(
                                                Button::new(format!("git-rm-prune-{}", rm.name))
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(busy)
                                                    .child("Prune")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.fetch_prune_git_remote_action(rm_prune.clone(), cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("git-rm-del-{}", rm.name))
                                                    .danger()
                                                    .xsmall()
                                                    .disabled(busy)
                                                    .child("×")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_git_remote_action(rm_del.clone(), cx);
                                                    })),
                                            )
                                    })),
                            )
                        })
                        .when(self.git_tools.git_history_subtab == 4, |col| {
                            let is_pickaxe = self.git_tools.git_log_search_mode == review::GitLogSearchMode::CodePickaxe;
                            col.child(
                                div()
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                Button::new("git-search-mode-btn")
                                                    .secondary()
                                                    .xsmall()
                                                    .child(if is_pickaxe { "Code -S" } else { "Msg --grep" })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_git_log_search_mode_action(cx);
                                                    })),
                                            )
                                            .when_some(self.git_tools.git_log_search_input.as_ref(), |r, inp| {
                                                r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                            })
                                            .child(
                                                Button::new("git-search-run-btn")
                                                    .primary()
                                                    .xsmall()
                                                    .disabled(self.git_tools.git_log_search_busy)
                                                    .child(self.tr("搜索", "Find"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.search_git_log_action(cx);
                                                    })),
                                            ),
                                    )
                                    .children(self.git_tools.git_log_search_hits.iter().take(12).map(|hit| {
                                        let h_diff = hit.hash.clone();
                                        let h_ai = hit.hash.clone();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .px(px(4.))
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
                                                        "{} · {} · {}",
                                                        hit.short_hash, hit.author, hit.subject
                                                    )),
                                            )
                                            .child(
                                                Button::new(format!("gsearch-diff-{}", hit.short_hash))
                                                    .ghost()
                                                    .xsmall()
                                                    .child("Diff")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.inspect_commit_diff_action(h_diff.clone(), cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("gsearch-ai-{}", hit.short_hash))
                                                    .ghost()
                                                    .xsmall()
                                                    .child("AI")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.explain_commit_with_ai_action(
                                                            h_ai.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                    })),
                            )
                        })
                        .when(self.git_tools.git_history_subtab == 5, |col| {
                            col.child(
                                div()
                                    .v_flex()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .when_some(self.git_tools.git_compare_base_input.as_ref(), |r, inp| {
                                                r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                            })
                                            .child(div().w(px(14.)).text_size(px(10.5)).child("→"))
                                            .when_some(self.git_tools.git_compare_head_input.as_ref(), |r, inp| {
                                                r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                            })
                                            .child(
                                                Button::new("git-ref-compare-run-btn")
                                                    .primary()
                                                    .xsmall()
                                                    .disabled(self.git_tools.git_compare_busy)
                                                    .child(self.tr("对比", "Compare"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.compare_git_refs_action(cx);
                                                    })),
                                            ),
                                    )
                                    .when_some(self.git_tools.git_compare_report.clone(), |box_el, rep| {
                                        box_el.child(
                                            div()
                                                .p_2()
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
                                                        .flex_wrap()
                                                        .gap(px(4.))
                                                        .child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .font_semibold()
                                                                .child(format!(
                                                                    "{} → {} · {} commits · {}",
                                                                    rep.base_ref,
                                                                    rep.head_ref,
                                                                    rep.commit_count,
                                                                    rep.shortstat
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .h_flex()
                                                                .gap(px(4.))
                                                                .child(
                                                                    Button::new("git-cmp-ai-review-btn")
                                                                        .secondary()
                                                                        .xsmall()
                                                                        .disabled(self.is_executing)
                                                                        .child(self.tr("AI 发布审查", "AI Review"))
                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                            this.ask_ai_review_ref_compare_action(cx);
                                                                        })),
                                                                )
                                                                .child(
                                                                    Button::new("git-cmp-fill-release-btn")
                                                                        .primary()
                                                                        .xsmall()
                                                                        .child(self.tr("填入 Release Notes", "Fill Release Notes"))
                                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                                            this.fill_gh_release_notes_from_compare_action(window, cx);
                                                                        })),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("git-compare-commits-scroll")
                                                        .max_h(px(130.))
                                                        .overflow_y_scroll()
                                                        .v_flex()
                                                        .gap(px(2.))
                                                        .font_family(cx.theme().mono_font_family.clone())
                                                        .text_size(px(10.))
                                                        .children(rep.commits.iter().take(40).enumerate().map(
                                                            |(cidx, (h, subj))| {
                                                                let hc = h.clone();
                                                                div()
                                                                    .h_flex()
                                                                    .items_center()
                                                                    .gap(px(6.))
                                                                    .child(
                                                                        Button::new(format!("gcmp-h-{cidx}"))
                                                                            .ghost()
                                                                            .xsmall()
                                                                            .child(h.clone())
                                                                            .on_click(cx.listener(
                                                                                move |this, _, _, cx| {
                                                                                    this.inspect_commit_diff_action(
                                                                                        hc.clone(),
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .min_w_0()
                                                                            .truncate()
                                                                            .child(subj.clone()),
                                                                    )
                                                            },
                                                        )),
                                                ),
                                        )
                                    }),
                            )
                        })
                        .when(self.git_tools.git_history_subtab == 6, |col| {
                            let bst = self.git_tools.git_bisect_state.clone();
                            let b_busy = self.git_tools.git_bisect_busy;
                            col.child(
                                div()
                                    .p_2()
                                    .rounded(px(6.))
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
                                                    .text_size(px(11.))
                                                    .font_semibold()
                                                    .text_color(rgb(if bst.active {
                                                        colors.workflow_active
                                                    } else {
                                                        colors.accent_green
                                                    }))
                                                    .child(if bst.active {
                                                        format!(
                                                            "Bisect Active · {} {}",
                                                            bst.current_hash, bst.current_subject
                                                        )
                                                    } else {
                                                        self.tr("Git Bisect 二分定位回归", "Git Bisect Regression Finder").into()
                                                    }),
                                            )
                                            .child(
                                                Button::new("git-bisect-refresh-btn")
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(b_busy)
                                                    .child(self.tr("刷新状态", "Refresh"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.refresh_git_bisect_action(cx);
                                                    })),
                                            ),
                                    )
                                    .when(!bst.steps_hint.is_empty(), |box_col| {
                                        box_col.child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .child(bst.steps_hint.clone()),
                                        )
                                    })
                                    .when(!bst.active, |box_col| {
                                        box_col
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .when_some(self.git_tools.git_bisect_bad_input.as_ref(), |r, inp| {
                                                        r.child(div().w(px(110.)).child(Input::new(inp).h(px(24.))))
                                                    })
                                                    .when_some(self.git_tools.git_bisect_good_input.as_ref(), |r, inp| {
                                                        r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                                    })
                                                    .child(
                                                        Button::new("git-bisect-start-btn")
                                                            .primary()
                                                            .xsmall()
                                                            .disabled(b_busy)
                                                            .child("Start Bisect")
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.start_git_bisect_action(cx);
                                                            })),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .when_some(self.git_tools.git_bisect_cmd_input.as_ref(), |r, inp| {
                                                        r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                                    })
                                                    .child(
                                                        Button::new("git-bisect-run-btn")
                                                            .secondary()
                                                            .xsmall()
                                                            .disabled(b_busy)
                                                            .child("Auto Run")
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.run_git_bisect_cmd_action(cx);
                                                            })),
                                                    ),
                                            )
                                    })
                                    .when(bst.active, |box_col| {
                                        box_col.child(
                                            div()
                                                .h_flex()
                                                .flex_wrap()
                                                .gap(px(4.))
                                                .child(
                                                    Button::new("git-bisect-good-btn")
                                                        .primary()
                                                        .xsmall()
                                                        .disabled(b_busy)
                                                        .child("Good")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.step_git_bisect_action(review::GitBisectAction::Good, cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new("git-bisect-bad-btn")
                                                        .danger()
                                                        .xsmall()
                                                        .disabled(b_busy)
                                                        .child("Bad")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.step_git_bisect_action(review::GitBisectAction::Bad, cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new("git-bisect-skip-btn")
                                                        .secondary()
                                                        .xsmall()
                                                        .disabled(b_busy)
                                                        .child("Skip")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.step_git_bisect_action(review::GitBisectAction::Skip, cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new("git-bisect-reset-btn")
                                                        .ghost()
                                                        .xsmall()
                                                        .disabled(b_busy)
                                                        .child("Reset")
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.step_git_bisect_action(review::GitBisectAction::Reset, cx);
                                                        })),
                                                ),
                                        )
                                    })
                                    .when_some(bst.culprit_commit.clone(), |box_col, culprit| {
                                        let cul_ai = culprit.clone();
                                        box_col.child(
                                            div()
                                                .p(px(6.))
                                                .rounded(px(6.))
                                                .bg(rgba(colors.destructive_surface))
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(colors.workflow_error))
                                                        .child(culprit),
                                                )
                                                .child(
                                                    Button::new("git-bisect-culprit-ai")
                                                        .primary()
                                                        .xsmall()
                                                        .disabled(self.is_executing)
                                                        .child(self.tr("AI 分析罪魁提交", "Analyze Culprit"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.send_bisect_culprit_to_ai(cul_ai.clone(), cx);
                                                        })),
                                                ),
                                        )
                                    })
                                    .when(!bst.log_tail.is_empty(), |box_col| {
                                        box_col.child(
                                            div()
                                                .id("git-bisect-log-scroll")
                                                .max_h(px(110.))
                                                .overflow_y_scroll()
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_size(px(10.))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .v_flex()
                                                .gap(px(1.))
                                                .children(bst.log_tail.into_iter().map(|line| div().child(line))),
                                        )
                                    }),
                            )
                        })
                        .when_some(self.git_tools.commit_diff_preview.as_ref(), |col, detail| {
                            let explain_hash = detail.hash.clone();
                            col.child(
                                div()
                                    .id("commit-diff-preview-scroll")
                                    .max_h(px(200.))
                                    .overflow_y_scroll()
                                    .p_2()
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
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .font_semibold()
                                                    .child(format!(
                                                        "{} · {}",
                                                        detail.short_hash, detail.header
                                                    )),
                                            )
                                            .child(
                                                Button::new("cm-diff-copy-patch")
                                                    .ghost()
                                                    .xsmall()
                                                    .child(self.tr("复制 Patch", "Copy"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(detail) =
                                                            this.git_tools.commit_diff_preview.as_ref()
                                                        {
                                                            cx.write_to_clipboard(
                                                                gpui::ClipboardItem::new_string(
                                                                    detail.diff_text.clone(),
                                                                ),
                                                            );
                                                            this.status_message = this
                                                                .tr(
                                                                    "已复制 Commit Patch",
                                                                    "Copied commit patch",
                                                                )
                                                                .into();
                                                            cx.notify();
                                                        }
                                                    })),
                                            )
                                            .child(
                                                Button::new("cm-diff-explain-btn")
                                                    .ghost()
                                                    .xsmall()
                                                    .child("AI")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.explain_commit_with_ai_action(
                                                            explain_hash.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new("cm-diff-close")
                                                    .ghost()
                                                    .xsmall()
                                                    .child("×")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.git_tools.commit_diff_preview = None;
                                                        this.notify_review(cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(10.))
                                            .child(detail.diff_text.clone()),
                                    ),
                            )
                        })
                        .when(
                            self.git_tools.git_history_subtab == 1 && !self.git_tools.git_graph_entries.is_empty(),
                            |col| {
                                col.children(self.git_tools.git_graph_entries.iter().take(18).map(|g| {
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(10.))
                                        .child(div().text_color(rgb(colors.link)).child(g.graph_prefix.clone()))
                                        .child(div().text_color(rgba(colors.foreground_subtle)).child(g.hash.clone()))
                                        .when(!g.refs.is_empty(), |r| {
                                            r.child(div().text_color(rgb(colors.accent_green)).child(format!("({})", g.refs)))
                                        })
                                        .child(div().flex_1().min_w_0().truncate().child(g.subject.clone()))
                                }))
                            },
                        )
                        .when(
                            self.git_tools.git_history_subtab == 2 && !self.git_tools.git_reflog_entries.is_empty(),
                            |col| {
                                col.children(self.git_tools.git_reflog_entries.iter().take(12).enumerate().map(
                                    |(ridx, rf)| {
                                        let h = rf.hash.clone();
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
                                                    .text_size(px(10.))
                                                    .text_color(rgba(colors.foreground_subtle))
                                                    .child(format!(
                                                        "{} {} · {} ({})",
                                                        rf.hash, rf.selector, rf.action, rf.relative_time
                                                    )),
                                            )
                                            .child(
                                                Button::new(format!("rf-restore-{ridx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .disabled(busy)
                                                    .child(self.tr("软恢复", "Soft Restore"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.restore_reflog_entry_action(
                                                            h.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                    },
                                ))
                            },
                        )
                        .when(!self.review_ui.stash_diff_preview.is_empty(), |col| {
                            col.child(
                                div()
                                    .v_flex()
                                    .gap(px(4.))
                                    .p_2()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(colors.card_border))
                                    .bg(rgb(colors.card_bg))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_semibold()
                                                    .child("Stash Diff Preview"),
                                            )
                                            .child(
                                                Button::new("stash-diff-close")
                                                    .ghost()
                                                    .xsmall()
                                                    .child("×")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.review_ui.stash_diff_preview.clear();
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(10.))
                                            .child(self.review_ui.stash_diff_preview.clone()),
                                    ),
                            )
                        }),
                )
    }
}
