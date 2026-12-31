use super::*;

impl PiDesktopApp {
    pub(super) fn append_review_diff_workspace_pane(
        &self,
        mut content: Div,
        files: &[&str],
        state: ReviewPanelState,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        if let Some(pr_num) = self.gh.active_pr_diff_number {
            let pr_files = &self.gh.active_pr_diff_files;
            let active_file = self.gh.active_pr_diff_selected.as_deref();
            content = content
                .child(
                    div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(colors.link))
                        .bg(rgba(colors.card_user_bg))
                        .v_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div().text_size(px(12.)).font_semibold().child(format!(
                                        "PR #{pr_num} Diff ({} files)",
                                        pr_files.len()
                                    )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .when(!self.review.comments.is_empty(), |r| {
                                            r.child(
                                                Button::new("pr-diff-publish-comments")
                                                    .primary()
                                                    .xsmall()
                                                    .child(self.tr("提交行内评论", "Post Comments"))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.submit_pr_review_action(
                                                                pr_num, window, cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                        })
                                        .child(
                                            Button::new("pr-diff-close")
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("退出 PR Diff", "Exit PR Diff"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.close_active_pr_diff(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(div().h_flex().flex_wrap().gap(px(4.)).children(
                            pr_files.iter().enumerate().map(|(fidx, (fpath, _))| {
                                let is_sel = active_file == Some(fpath.as_str());
                                let click_path = fpath.clone();
                                Button::new(format!("pr-diff-file-{fidx}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(is_sel)
                                    .child(fpath.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_pr_diff_file(click_path.clone(), cx);
                                    }))
                            }),
                        )),
                )
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h(px(160.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .overflow_hidden()
                        .child(self.review_diff_body(colors, cx)),
                );
        } else {
            match state {
                ReviewPanelState::Loading => {
                    content = content.child(self.review_status_surface(
                        colors,
                        self.tr("正在读取变更…", "Loading changes…"),
                        false,
                    ));
                }
                ReviewPanelState::Error => {
                    let error_text = self.review.error.clone().unwrap_or_else(|| {
                        self.tr("无法读取变更", "Could not read changes")
                            .to_string()
                    });
                    let git_missing = review::is_git_unavailable_message(&error_text);
                    let not_git_repo =
                        !git_missing && review::is_not_git_repository_message(&error_text);
                    let display_text = if not_git_repo {
                        self.tr(
                            "当前工作区尚未初始化 Git 仓库，无法对比未暂存 / 已暂存变更。你可以直接初始化 Git 仓库，或切换到已有 Git 项目目录。",
                            "This workspace is not a Git repository yet, so unstaged and staged diffs are unavailable. Initialize a Git repository below or open an existing Git project.",
                        )
                        .to_string()
                    } else {
                        error_text
                    };
                    content =
                        content.child(
                            div()
                                .id("review-error-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .v_flex()
                                .gap_2()
                                .child(self.review_status_surface(
                                    colors,
                                    display_text,
                                    !not_git_repo,
                                ))
                                .when(not_git_repo, |col| {
                                    col.child(
                                        div().px_3().child(
                                            Button::new("init-git-repository-btn")
                                                .outline()
                                                .small()
                                                .child(self.tr(
                                                    "初始化 Git 仓库",
                                                    "Initialize Git Repository",
                                                ))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let ws = this.active_workspace_dir();
                                                    let task = this.runtime.spawn(async move {
                                                        review::init_repository(&ws).await
                                                    });
                                                    cx.spawn(async move |this, cx| {
                                                        let res = task.await;
                                                        let _ = this.update(cx, |this, cx| {
                                                            match res {
                                                                Ok(Ok(_)) => {
                                                                    this.status_message = this
                                                                        .tr(
                                                                            "已初始化 Git 仓库",
                                                                            "Initialized Git repository",
                                                                        )
                                                                        .into();
                                                                    this.refresh_review(cx);
                                                                }
                                                                Ok(Err(err)) => {
                                                                    this.status_message =
                                                                        format!("{err:#}");
                                                                }
                                                                Err(err) => {
                                                                    this.status_message =
                                                                        format!("{err}");
                                                                }
                                                            }
                                                            this.notify_review(cx);
                                                            cx.notify();
                                                        });
                                                    })
                                                    .detach();
                                                })),
                                        ),
                                    )
                                })
                                .when(git_missing, |col| {
                                    col.child(
                                        div().px_3().child(
                                            Button::new("open-git-download-page")
                                                .outline()
                                                .small()
                                                .child(self.tr(
                                                    "打开 Git 下载页",
                                                    "Open Git download page",
                                                ))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Err(err) =
                                                        crate::open_external::open_external_url(
                                                            "https://git-scm.com/downloads",
                                                        )
                                                    {
                                                        this.status_message = err.to_string();
                                                        cx.notify();
                                                    }
                                                })),
                                        ),
                                    )
                                }),
                        );
                }
                ReviewPanelState::Empty => {
                    let message = if self.review.files.is_empty() {
                        self.tr("此分类没有变更", "No changes in this category")
                    } else {
                        self.tr("没有匹配的文件", "No matching files")
                    };
                    content = content.child(self.review_status_surface(colors, message, false));
                }
                ReviewPanelState::Ready => {
                    let files_scroll = self.review_ui.review_files_scroll.clone();
                    let diff_query = self
                        .review_ui
                        .review_diff_search_input
                        .read(cx)
                        .value()
                        .to_string();
                    let diff_hits = {
                        let ver = self.review.diff_version;
                        let mut cache = self.caches.review_search_hits_cache.borrow_mut();
                        if let Some((c_ver, c_q, c_hits)) = cache.as_ref() {
                            if *c_ver == ver && *c_q == diff_query {
                                *c_hits
                            } else {
                                let hits = review::count_diff_search_matches(
                                    &self.review.diff,
                                    &diff_query,
                                );
                                *cache = Some((ver, diff_query.clone(), hits));
                                hits
                            }
                        } else {
                            let hits =
                                review::count_diff_search_matches(&self.review.diff, &diff_query);
                            *cache = Some((ver, diff_query.clone(), hits));
                            hits
                        }
                    };
                    content = content
                    .child(
                        div()
                            .v_flex()
                            .flex_shrink_0()
                            .gap_1()
                            .child({
                                let viewed_cnt = files
                                    .iter()
                                    .filter(|p| self.review.viewed_files.contains(**p))
                                    .count();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(format!(
                                                "{} · {}",
                                                self.tr("文件", "Files"),
                                                files.len()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(1.))
                                                    .rounded(px(5.))
                                                    .bg(rgba(colors.card_user_bg))
                                                    .text_size(px(10.))
                                                    .text_color(rgba(colors.foreground_subtle))
                                                    .child(format!(
                                                        "{}/{} {}",
                                                        viewed_cnt,
                                                        files.len(),
                                                        self.tr("已审阅", "Viewed")
                                                    )),
                                            )
                                            .child(
                                                Button::new("review-hide-viewed-btn")
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(self.review.hide_viewed)
                                                    .child(self.tr("隐藏已阅", "Hide Viewed"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_hide_viewed_files_action(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("review-mark-all-viewed-btn")
                                                    .ghost()
                                                    .xsmall()
                                                    .child(self.tr("全标已阅", "Mark All"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.mark_all_review_files_viewed_action(cx);
                                                    })),
                                            )
                                            .when(viewed_cnt > 0, |r| {
                                                r.child(
                                                    Button::new("review-clear-viewed-btn")
                                                        .ghost()
                                                        .xsmall()
                                                        .child(self.tr("清空", "Clear"))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.clear_viewed_review_files_action(cx);
                                                        })),
                                                )
                                            }),
                                    )
                            })
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(Input::new(&self.review_ui.review_file_filter_input).h(px(24.))),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(Input::new(&self.review_ui.review_diff_search_input).h(px(24.))),
                                    )
                                    .when(!diff_query.trim().is_empty(), |r| {
                                        r.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(rgba(colors.card_user_bg))
                                                .text_size(px(10.5))
                                                .text_color(if diff_hits > 0 {
                                                    rgb(colors.accent_green)
                                                } else {
                                                    rgba(colors.foreground_subtle)
                                                })
                                                .child(format!("{diff_hits} hits")),
                                        )
                                    }),
                            )
                            .when(
                                files.iter().any(|path| {
                                    let f = path.rsplit(['/', '\\']).next().unwrap_or(*path);
                                    f.starts_with("_tmp_")
                                        || f.starts_with("tmp_")
                                        || f.starts_with("diag_")
                                        || f.ends_with(".bak")
                                        || path.contains(".dsh-acl-recovery")
                                        || path.contains(".ocr-pages")
                                }),
                                |col| {
                                    let temp_cnt = files
                                        .iter()
                                        .filter(|path| {
                                            let f =
                                                path.rsplit(['/', '\\']).next().unwrap_or(**path);
                                            f.starts_with("_tmp_")
                                                || f.starts_with("tmp_")
                                                || f.starts_with("diag_")
                                                || f.ends_with(".bak")
                                                || path.contains(".dsh-acl-recovery")
                                                || path.contains(".ocr-pages")
                                        })
                                        .count();
                                    let exp = self.overlay_ui.review_temp_scripts_expanded;
                                    let lbl = if self.language == Language::Chinese {
                                        if exp {
                                            format!("▾ 临时脚本与过程产物（{temp_cnt} 个已展开）")
                                        } else {
                                            format!("▸ 临时脚本与过程产物（{temp_cnt} 个已折叠）")
                                        }
                                    } else if exp {
                                        format!("▾ Temporary scripts & scratch files ({temp_cnt} shown)")
                                    } else {
                                        format!("▸ Temporary scripts & scratch files ({temp_cnt} folded)")
                                    };
                                    col.child(
                                        Button::new("review-toggle-temp-scripts")
                                            .ghost()
                                            .xsmall()
                                            .justify_start()
                                            .child(lbl)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.overlay_ui.review_temp_scripts_expanded =
                                                    !this.overlay_ui.review_temp_scripts_expanded;
                                                this.notify_review(cx);
                                            })),
                                    )
                                },
                            )
                            .child(
                                div()
                                    .id("review-files")
                                    .v_flex()
                                    .gap(px(2.))
                                    .max_h(px(150.))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.review_ui.review_files_scroll)
                                    .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                                        let delta_y =
                                            event.delta.pixel_delta(window.line_height()).y
                                                / px(1.);
                                        let offset = -files_scroll.offset().y / px(1.);
                                        let maximum = files_scroll.max_offset().y / px(1.);
                                        if crate::transcript_scroll::nested_wheel_captures(
                                            delta_y, offset, maximum,
                                        ) {
                                            cx.stop_propagation();
                                        }
                                    })
                                    .children({
                                        let file_filter_q = self
                                            .review_ui.review_file_filter_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let show_temp =
                                            self.overlay_ui.review_temp_scripts_expanded
                                                || !file_filter_q.is_empty();
                                        files
                                            .iter()
                                            .copied()
                                            .filter(move |path| {
                                                let file_name = path
                                                    .rsplit(['/', '\\'])
                                                    .next()
                                                    .unwrap_or(*path);
                                                let is_temp_artifact = file_name.starts_with("_tmp_")
                                                    || file_name.starts_with("tmp_")
                                                    || file_name.starts_with("diag_")
                                                    || file_name.ends_with(".bak")
                                                    || path.contains(".dsh-acl-recovery")
                                                    || path.contains(".ocr-pages");
                                                (show_temp || !is_temp_artifact)
                                                    && (!self.review.hide_viewed
                                                        || !self.review.viewed_files.contains(*path))
                                                    && (file_filter_q.is_empty()
                                                        || crate::workbench::contains_ignore_case(
                                                            path,
                                                            &file_filter_q,
                                                        ))
                                            })
                                            .map(|path| {
                                        let action_path = path.to_string();
                                        let stage_path = action_path.clone();
                                        let discard_path = action_path.clone();
                                        let view_path = action_path.clone();
                                        let is_viewed = self.review.viewed_files.contains(path);
                                        let mode = self.review.mode;
                                        let selected =
                                            self.review.selected.as_deref() == Some(path);
                                        let busy = self.review_ui.review_action_busy;
                                        div()
                                            .id(format!("review-file-row-{path}"))
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .w_full()
                                            .when(is_viewed, |row| row.opacity(0.65))
                                            .child(
                                                Button::new(format!("review-viewed-{path}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(is_viewed)
                                                    .child(if is_viewed { "✓" } else { "○" })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if !this.review.viewed_files.remove(&view_path) {
                                                            this.review.viewed_files.insert(view_path.clone());
                                                        }
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        action(
                                                            format!("review-file-{path}"),
                                                            path.to_string(),
                                                            Glyph::File,
                                                        )
                                                        .w_full()
                                                        .selected(selected)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.review.selected =
                                                                    Some(action_path.clone());
                                                                this.review_ui.review_comment_target = None;
                                                                this.refresh_review(cx);
                                                            },
                                                        )),
                                                    ),
                                            )
                                            .child(match mode {
                                                review::ReviewMode::Staged => icon_button(
                                                    format!("review-unstage-{stage_path}"),
                                                    self.tr("取消暂存", "Unstage file"),
                                                    Glyph::X,
                                                )
                                                .disabled(busy)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.unstage_review_file(
                                                        stage_path.clone(),
                                                        cx,
                                                    );
                                                })),
                                                _ => icon_button(
                                                    format!("review-stage-{stage_path}"),
                                                    self.tr("暂存文件", "Stage file"),
                                                    Glyph::Plus,
                                                )
                                                .disabled(busy)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.stage_review_file(stage_path.clone(), cx);
                                                })),
                                            })
                                            .child({
                                                let stash_path = discard_path.clone();
                                                icon_button(
                                                    format!("review-stash-file-{stash_path}"),
                                                    self.tr("仅暂存该文件到 Stash", "Stash this file only"),
                                                    Glyph::Archive,
                                                )
                                                .disabled(busy)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.stash_single_file_action(
                                                        stash_path.clone(),
                                                        cx,
                                                    );
                                                }))
                                            })
                                            .child(
                                                icon_button(
                                                    format!("review-discard-{discard_path}"),
                                                    self.tr("丢弃更改", "Discard changes"),
                                                    Glyph::X,
                                                )
                                                .disabled(busy)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.discard_review_file(
                                                        discard_path.clone(),
                                                        mode,
                                                        cx,
                                                    );
                                                })),
                                            )
                                    })
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_h(px(160.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_3()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(rgba(colors.card_border))
                                    .bg(rgba(colors.card_user_bg))
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(12.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .truncate()
                                            .child(
                                                self.review
                                                    .selected
                                                    .clone()
                                                    .unwrap_or_else(|| self.tr("差异", "Diff").to_string()),
                                            ),
                                    )
                                    .when(self.review.selected.is_some(), |hdr| {
                                        hdr.child(
                                            Button::new("review-wrap-toggle")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.preferences.diff_word_wrap)
                                                .child(self.tr("换行 Wrap", "Wrap"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_diff_word_wrap_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("review-history-toggle")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.git_tools.file_history_visible)
                                                .child(self.tr("文件历史", "History"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_file_history_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("review-blame-toggle")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.git_tools.blame_visible)
                                                .child(self.tr("Blame 追溯", "Blame"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_git_blame_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("review-inline-edit-toggle")
                                                .ghost()
                                                .xsmall()
                                                .selected(self.review_ui.review_inline_edit_open)
                                                .child(if self.review_ui.review_inline_edit_open {
                                                    self.tr("取消编辑", "Cancel Edit")
                                                } else {
                                                    self.tr("行内编辑", "Inline Edit")
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.toggle_review_inline_editor(window, cx);
                                                })),
                                        )
                                    }),
                            )
                            .when_some(
                                {
                                    let ver = self.review.diff_version;
                                    let syms = {
                                        let mut cache = self.caches.review_symbols_cache.borrow_mut();
                                        if let Some((c_ver, c_syms)) = cache.as_ref() {
                                            if *c_ver == ver {
                                                c_syms.clone()
                                            } else {
                                                let built = std::sync::Arc::new(
                                                    review::extract_diff_symbols(&self.review.diff),
                                                );
                                                *cache = Some((ver, built.clone()));
                                                built
                                            }
                                        } else {
                                            let built = std::sync::Arc::new(
                                                review::extract_diff_symbols(&self.review.diff),
                                            );
                                            *cache = Some((ver, built.clone()));
                                            built
                                        }
                                    };
                                    (!syms.is_empty()).then_some(syms)
                                },
                                |box_div, syms| {
                                    let target_file = self.review.selected.clone().unwrap_or_default();
                                    box_div.child(
                                        div()
                                            .px_2()
                                            .py_1()
                                            .border_b_1()
                                            .border_color(rgba(colors.card_border))
                                            .h_flex()
                                            .flex_wrap()
                                            .gap(px(4.))
                                            .children(syms.iter().take(8).enumerate().map(
                                                |(sidx, (sym, line))| {
                                                    let tf = target_file.clone();
                                                    let line = *line;
                                                    Button::new(format!("diff-sym-{sidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(format!("{sym} :{line}"))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if !tf.is_empty() {
                                                                this.review_ui.review_highlight_line =
                                                                    Some((tf.clone(), line));
                                                                cx.notify();
                                                            }
                                                        }))
                                                },
                                            )),
                                    )
                                },
                            )
                            .when(self.git_tools.blame_visible && !self.git_tools.blame_lines.is_empty(), |box_div| {
                                box_div.child(
                                    div()
                                        .px_2()
                                        .py(px(4.))
                                        .border_b_1()
                                        .border_color(rgba(colors.card_border))
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_wrap()
                                                .gap(px(6.))
                                                .text_size(px(10.))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .children(self.git_tools.blame_ownership.iter().map(|st| {
                                                    div()
                                                        .px(px(5.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .bg(rgba(colors.card_user_bg))
                                                        .child(format!(
                                                            "{} · {} ({:.0}%)",
                                                            st.author, st.line_count, st.share_pct
                                                        ))
                                                })),
                                        )
                                        .child(
                                            Button::new("blame-ai-explain-btn")
                                                .secondary()
                                                .xsmall()
                                                .disabled(self.is_executing)
                                                .child(self.tr("AI 解读演进", "Explain History"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ask_ai_explain_blame_history_action(cx);
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("review-blame-scroll")
                                        .max_h(px(220.))
                                        .overflow_y_scroll()
                                        .p_2()
                                        .border_b_1()
                                        .border_color(rgba(colors.card_border))
                                        .v_flex()
                                        .gap(px(2.))
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(10.))
                                        .children(self.git_tools.blame_lines.iter().take(120).enumerate().map(
                                            |(bidx, bl)| {
                                                let chash = bl.commit_short.clone();
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        Button::new(format!("blame-commit-{bidx}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .child(bl.commit_short.clone())
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.inspect_commit_diff_action(
                                                                        chash.clone(),
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(90.))
                                                            .truncate()
                                                            .text_color(rgba(colors.foreground_subtle))
                                                            .child(bl.author.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(34.))
                                                            .text_color(rgba(colors.foreground_subtlest))
                                                            .child(format!("L{}", bl.line_no)),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .truncate()
                                                            .child(bl.text.clone()),
                                                    )
                                            },
                                        )),
                                )
                            })
                            .when(self.git_tools.file_history_visible, |box_div| {
                                box_div.child(
                                    div()
                                        .p_2()
                                        .border_b_1()
                                        .border_color(rgba(colors.card_border))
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
                                                        .child(self.tr("单文件 Git 演进历史", "Single-File Git History")),
                                                )
                                                .when(self.git_tools.file_history_loading, |r| {
                                                    r.child(
                                                        div()
                                                            .text_size(px(10.))
                                                            .text_color(rgba(colors.foreground_subtle))
                                                            .child(self.tr("加载中...", "Loading...")),
                                                    )
                                                }),
                                        )
                                        .when(
                                            !self.git_tools.file_history_loading && self.git_tools.file_history_entries.is_empty(),
                                            |c| {
                                                c.child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .text_color(rgba(colors.foreground_subtlest))
                                                        .child(self.tr("暂无提交记录。", "No git history entries.")),
                                                )
                                            },
                                        )
                                        .when(!self.git_tools.file_history_entries.is_empty(), |c| {
                                            c.child(
                                                div()
                                                    .id("file-history-list-scroll")
                                                    .v_flex()
                                                    .gap(px(2.))
                                                    .max_h(px(130.))
                                                    .overflow_y_scroll()
                                                    .children(self.git_tools.file_history_entries.iter().map(|fh| {
                                                        let h_click = fh.hash.clone();
                                                        let h_restore = fh.hash.clone();
                                                        let path_restore = self
                                                            .review
                                                            .selected
                                                            .clone()
                                                            .or_else(|| self.ws_ops.selected_preview_file.clone())
                                                            .unwrap_or_default();
                                                        let is_confirm_restore = self
                                                            .git_tools.confirm_restore_file_ref
                                                            .as_ref()
                                                            == Some(&(h_restore.clone(), path_restore.clone()));
                                                        let active_h = self
                                                            .git_tools.file_history_diff_preview
                                                            .as_ref()
                                                            .is_some_and(|(h, _)| h == &fh.hash);
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .child(
                                                                div().flex_1().min_w_0().child(
                                                                    Button::new(format!("fh-entry-{}", fh.short_hash))
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .w_full()
                                                                        .justify_start()
                                                                        .selected(active_h)
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(10.5))
                                                                                .truncate()
                                                                                .child(format!(
                                                                                    "{} · {} · {} ({})",
                                                                                    fh.short_hash, fh.subject, fh.author, fh.relative_time
                                                                                )),
                                                                        )
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            this.load_file_history_commit_diff_action(
                                                                                h_click.clone(),
                                                                                cx,
                                                                            );
                                                                        })),
                                                                ),
                                                            )
                                                            .when(!path_restore.is_empty(), |r| {
                                                                r.child(
                                                                    Button::new(format!("fh-restore-{}", fh.short_hash))
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .selected(is_confirm_restore)
                                                                        .child(if is_confirm_restore {
                                                                            self.tr("确认恢复?", "Confirm?")
                                                                        } else {
                                                                            self.tr("恢复版本", "Restore")
                                                                        })
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            this.restore_file_from_ref_action(
                                                                                h_restore.clone(),
                                                                                path_restore.clone(),
                                                                                cx,
                                                                            );
                                                                        })),
                                                                )
                                                            })
                                                    })),
                                            )
                                        })
                                        .when_some(self.git_tools.file_history_diff_preview.clone(), |c, (h, diff_txt)| {
                                            c.child(
                                                div()
                                                    .id("file-history-diff-preview")
                                                    .mt_1()
                                                    .p(px(6.))
                                                    .max_h(px(160.))
                                                    .overflow_y_scroll()
                                                    .rounded(px(6.))
                                                    .bg(rgb(colors.root_bg))
                                                    .border_1()
                                                    .border_color(rgba(colors.card_border))
                                                    .v_flex()
                                                    .gap(px(3.))
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .justify_between()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_size(px(10.))
                                                                    .text_color(rgb(colors.link))
                                                                    .child(format!("Commit {}", h.chars().take(8).collect::<String>())),
                                                            )
                                                            .child(
                                                                Button::new("fh-diff-close")
                                                                    .ghost()
                                                                    .xsmall()
                                                                    .child("×")
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.git_tools.file_history_diff_preview = None;
                                                                        this.notify_review(cx);
                                                                    })),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(cx.theme().mono_font_family.clone())
                                                            .text_size(px(10.))
                                                            .child(diff_txt),
                                                    ),
                                            )
                                        }),
                                )
                            })
                            .child(if self.review_ui.review_inline_edit_open {
                                div()
                                    .p_2()
                                    .v_flex()
                                    .flex_1()
                                    .min_h(px(200.))
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_h(px(160.))
                                            .child(
                                                gpui_kit::component::input::Textarea::new(
                                                    &self.review_ui.review_inline_editor_input,
                                                )
                                                .h_full(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_end()
                                            .gap(px(6.))
                                            .child(
                                                Button::new("review-inline-edit-close")
                                                    .ghost()
                                                    .xsmall()
                                                    .child(self.tr("退出编辑", "Close Editor"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.review_ui.review_inline_edit_open =
                                                            false;
                                                        this.notify_review(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("review-inline-edit-save")
                                                    .primary()
                                                    .xsmall()
                                                    .child(self.tr("保存文件", "Save File"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.save_review_inline_edit(cx);
                                                    })),
                                            ),
                                    )
                                    .into_any_element()
                            } else if self.review_ui.review_all_files_mode {
                                self.review_all_files_body(files, colors, cx)
                            } else if let Some(sel) = self.review.selected.clone() {
                                if self.preferences.collapse_test_files_by_default
                                    && self.review_ui.review_collapsed_files.contains(&sel)
                                    && review::is_test_file_path(&sel)
                                {
                                    div()
                                        .p_3()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(rgba(colors.foreground_subtle))
                                                .child(self.tr(
                                                    "测试文件已按默认规则折叠",
                                                    "Test file collapsed by default",
                                                )),
                                        )
                                        .child(
                                            Button::new("review-expand-selected-test-file")
                                                .outline()
                                                .xsmall()
                                                .child(self.tr("展开 Diff", "Expand Diff"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_review_file_collapsed(&sel, cx);
                                                })),
                                        )
                                        .into_any_element()
                                } else {
                                    self.review_diff_body(colors, cx)
                                }
                            } else {
                                self.review_status_surface(
                                    colors,
                                    self.tr(
                                        "所选文件不在此分类中",
                                        "Selected file is not in this category",
                                    ),
                                    false,
                                )
                                .into_any_element()
                            }),
                    );
                }
            }
        }
        content
    }
}
