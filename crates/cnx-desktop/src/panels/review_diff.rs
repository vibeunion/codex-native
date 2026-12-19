use super::*;

type SplitDiffPair = (
    Option<(usize, review::DiffLine)>,
    Option<(usize, review::DiffLine)>,
);

impl PiDesktopApp {
    pub(super) fn review_status_surface(
        &self,
        colors: &ThemeColors,
        message: impl Into<SharedString>,
        error: bool,
    ) -> Div {
        div()
            .rounded(px(8.))
            .border_1()
            .border_color(rgba(if error {
                colors.destructive_border
            } else {
                colors.card_border
            }))
            .bg(if error {
                rgba(colors.destructive_surface)
            } else {
                rgb(colors.card_bg)
            })
            .p_3()
            .text_size(px(13.))
            .text_color(if error {
                rgb(colors.workflow_error)
            } else {
                rgba(colors.foreground_subtle)
            })
            .child(message.into())
    }

    pub(super) fn review_all_files_body(
        &self,
        files: &[&str],
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let dark = Theme::global(cx).is_dark();
        let mono_font = cx.theme().mono_font_family.clone();
        let code_px = self.code_text_px();
        let code_row_h = px((f32::from(code_px) * 1.45).round());
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            dark.hash(&mut hasher);
            self.preferences.code_font_size_px.hash(&mut hasher);
            files.len().hash(&mut hasher);
            for path in files {
                path.hash(&mut hasher);
                let collapsed = self.review_ui.review_collapsed_files.contains(*path);
                collapsed.hash(&mut hasher);
                if !collapsed {
                    if let Some(hunks) = self.review_ui.review_all_diffs.get(*path) {
                        hunks.len().hash(&mut hasher);
                        for hunk in hunks {
                            hunk.header.hash(&mut hasher);
                            hunk.lines.len().hash(&mut hasher);
                            if let Some(first) = hunk.lines.first() {
                                first.text.hash(&mut hasher);
                            }
                            if let Some(last) = hunk.lines.last() {
                                last.text.hash(&mut hasher);
                            }
                        }
                    } else {
                        0usize.hash(&mut hasher);
                    }
                }
            }
            hasher.finish()
        };

        let cached_hit = self
            .caches
            .review_all_files_cache
            .borrow()
            .as_ref()
            .and_then(|(cached_sig, rows)| {
                (*cached_sig == sig).then(|| std::sync::Arc::clone(rows))
            });
        let rows = if let Some(hit) = cached_hit {
            hit
        } else {
            let mut flat = Vec::new();
            for path in files {
                let collapsed = self.review_ui.review_collapsed_files.contains(*path);
                flat.push(AllFilesDiffRow::FileHeader {
                    path: (*path).to_string(),
                    collapsed,
                });
                if !collapsed {
                    if let Some(hunks) = self
                        .review_ui
                        .review_all_diffs
                        .get(*path)
                        .filter(|h| !h.is_empty())
                    {
                        for hunk in hunks {
                            flat.push(AllFilesDiffRow::HunkHeader(hunk.header.clone().into()));
                            for line in &hunk.lines {
                                let (bg_rgba, prefix) = match line.kind {
                                    review::DiffLineKind::Added => (0x16a34a20, "+"),
                                    review::DiffLineKind::Removed => (0xe0313120, "-"),
                                    review::DiffLineKind::Context => (0x00000000, " "),
                                };
                                flat.push(AllFilesDiffRow::Line {
                                    bg_rgba,
                                    prefix,
                                    text: line.text.clone().into(),
                                });
                            }
                        }
                    } else {
                        flat.push(AllFilesDiffRow::EmptyNotice);
                    }
                }
            }
            let arc = std::sync::Arc::new(flat);
            *self.caches.review_all_files_cache.borrow_mut() = Some((sig, arc.clone()));
            arc
        };

        if self.scroll_ui.review_all_files_sig.get() != sig {
            self.scroll_ui.review_all_files_list.reset(rows.len());
            self.scroll_ui.review_all_files_sig.set(sig);
        }

        let app_entity = cx.entity();
        let colors_copy = *colors;
        let empty_notice: SharedString = self
            .tr("（无文本 hunk 或加载中）", "(No diff hunks / loading)")
            .into();
        let line_color = if dark { rgb(0xe5e9f0) } else { rgb(0x1e293b) };

        div()
            .id("review-all-files-scroll")
            .flex_1()
            .min_h_0()
            .p_2()
            .v_flex()
            .child(
                gpui::list(
                    self.scroll_ui.review_all_files_list.clone(),
                    move |ix, _window, _cx| {
                        let Some(row) = rows.get(ix) else {
                            return div().into_any_element();
                        };
                        match row {
                            AllFilesDiffRow::FileHeader { path, collapsed } => {
                                let toggle_path = path.clone();
                                let app_click = app_entity.clone();
                                div()
                                    .when(ix > 0, |d| d.pt_2())
                                    .child(
                                        div()
                                            .rounded_t(px(8.))
                                            .when(*collapsed, |d| d.rounded_b(px(8.)))
                                            .border_1()
                                            .border_color(rgba(colors_copy.card_border))
                                            .bg(rgb(colors_copy.card_bg))
                                            .child(
                                                Button::new(format!("rev-all-toggle-{path}"))
                                                    .ghost()
                                                    .small()
                                                    .w_full()
                                                    .justify_start()
                                                    .px_2()
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .w_full()
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.))
                                                                    .font_medium()
                                                                    .truncate()
                                                                    .child(toggle_path.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .text_color(rgba(
                                                                        colors_copy
                                                                            .foreground_subtle,
                                                                    ))
                                                                    .child(if *collapsed {
                                                                        "▸"
                                                                    } else {
                                                                        "▾"
                                                                    }),
                                                            ),
                                                    )
                                                    .on_click(move |_, _, cx| {
                                                        app_click.update(cx, |this, cx| {
                                                            this.toggle_review_file_collapsed(
                                                                &toggle_path,
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            ),
                                    )
                                    .into_any_element()
                            }
                            AllFilesDiffRow::EmptyNotice => div()
                                .px_2()
                                .py_1()
                                .border_x_1()
                                .border_b_1()
                                .rounded_b(px(8.))
                                .border_color(rgba(colors_copy.card_border))
                                .text_size(px(11.))
                                .text_color(rgba(colors_copy.foreground_subtle))
                                .child(empty_notice.clone())
                                .into_any_element(),
                            AllFilesDiffRow::HunkHeader(header) => div()
                                .px_2()
                                .py(px(2.))
                                .border_t_1()
                                .border_x_1()
                                .border_color(rgba(colors_copy.card_border))
                                .bg(rgba(colors_copy.card_user_bg))
                                .font_family(mono_font.clone())
                                .text_size(code_px)
                                .line_height(code_row_h)
                                .text_color(rgba(colors_copy.foreground_subtle))
                                .child(header.clone())
                                .into_any_element(),
                            AllFilesDiffRow::Line {
                                bg_rgba,
                                prefix,
                                text,
                            } => div()
                                .px_2()
                                .border_x_1()
                                .border_color(rgba(colors_copy.card_border))
                                .bg(rgba(*bg_rgba))
                                .font_family(mono_font.clone())
                                .text_size(code_px)
                                .line_height(code_row_h)
                                .text_color(line_color)
                                .child(format!("{prefix}{text}"))
                                .into_any_element(),
                        }
                    },
                )
                .flex_1()
                .size_full(),
            )
            .into_any_element()
    }

    pub(super) fn review_diff_body(&self, colors: &ThemeColors, cx: &Context<Self>) -> AnyElement {
        let selected_file = self.review.selected.clone().unwrap_or_default();
        let is_untracked = self.review.mode == review::ReviewMode::Untracked;
        let dark = Theme::global(cx).is_dark();
        let split_view = self.review.layout == review::DiffViewLayout::Split;
        let container = div().id("review-diff").flex_1().min_h_0().h_full().v_flex();

        if !selected_file.is_empty() && self.review.viewed_files.contains(&selected_file) {
            let unmark_file = selected_file.clone();
            return container
                .p_4()
                .v_flex()
                .items_center()
                .justify_center()
                .gap_3()
                .child(
                    div()
                        .text_size(self.ui_text(13.))
                        .font_semibold()
                        .text_color(rgba(colors.foreground_subtle))
                        .child(format!(
                            "✓ {} — {}",
                            selected_file,
                            self.tr(
                                "此文件已标记为已审阅（已自动折叠）",
                                "File marked as viewed (collapsed)"
                            )
                        )),
                )
                .child(
                    Button::new("review-unmark-viewed-btn")
                        .secondary()
                        .xsmall()
                        .child(self.tr("取消已审阅并展开 Diff", "Unmark Viewed & Expand Diff"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.review.viewed_files.remove(&unmark_file);
                            this.notify_review(cx);
                        })),
                )
                .into_any_element();
        }

        if let Some(selected_path) = self.review.selected.as_deref() {
            if self.review_ui.review_image_path.as_deref() == Some(selected_path)
                && (self.review_ui.review_image_before.is_some()
                    || self.review_ui.review_image_after.is_some())
            {
                let before_card = self
                    .review_ui
                    .review_image_before
                    .clone()
                    .map(|img_handle| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .v_flex()
                            .gap(px(4.))
                            .p_2()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .text_color(rgb(colors.workflow_error))
                                    .child("Before (HEAD)"),
                            )
                            .child(
                                gpui_kit::img(img_handle)
                                    .max_h(px(220.))
                                    .max_w_full()
                                    .object_fit(gpui_kit::ObjectFit::Contain)
                                    .rounded(px(4.)),
                            )
                    });
                let after_card = self.review_ui.review_image_after.clone().map(|img_handle| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap(px(4.))
                        .p_2()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_semibold()
                                .text_color(rgb(colors.accent_green))
                                .child("After (Working)"),
                        )
                        .child(
                            gpui_kit::img(img_handle)
                                .max_h(px(220.))
                                .max_w_full()
                                .object_fit(gpui_kit::ObjectFit::Contain)
                                .rounded(px(4.)),
                        )
                });
                return container
                    .p_3()
                    .v_flex()
                    .gap_3()
                    .child(
                        div()
                            .h_flex()
                            .items_start()
                            .gap_3()
                            .children(before_card)
                            .children(after_card),
                    )
                    .into_any_element();
            }
        }

        let need_rebuild = {
            let cache = self.caches.review_diff_cache.borrow();
            match cache.as_ref() {
                Some(c) => {
                    c.is_untracked != is_untracked
                        || c.dark != dark
                        || c.split_view != split_view
                        || c.text_primary != colors.text_primary
                        || c.accent_green != colors.accent_green
                        || c.workflow_error != colors.workflow_error
                        || c.selected_file != selected_file
                        || c.diff_version != self.review.diff_version
                        || c.diff_len != self.review.diff.len()
                }
                None => true,
            }
        };
        if need_rebuild {
            let parsed = if !is_untracked {
                review::parse_unified_diff(&self.review.diff)
            } else {
                Vec::new()
            };
            let hunks = parsed
                .into_iter()
                .map(|hunk| {
                    let rows = if split_view {
                        let mut indexed_pairs: Vec<SplitDiffPair> = Vec::new();
                        let mut l_cursor = 0usize;
                        let hlines = &hunk.lines;
                        while l_cursor < hlines.len() {
                            match hlines[l_cursor].kind {
                                review::DiffLineKind::Context => {
                                    let entry = (l_cursor, hlines[l_cursor].clone());
                                    indexed_pairs.push((Some(entry.clone()), Some(entry)));
                                    l_cursor += 1;
                                }
                                review::DiffLineKind::Removed => {
                                    let mut removed = Vec::new();
                                    while l_cursor < hlines.len()
                                        && hlines[l_cursor].kind == review::DiffLineKind::Removed
                                    {
                                        removed.push((l_cursor, hlines[l_cursor].clone()));
                                        l_cursor += 1;
                                    }
                                    let mut added = Vec::new();
                                    while l_cursor < hlines.len()
                                        && hlines[l_cursor].kind == review::DiffLineKind::Added
                                    {
                                        added.push((l_cursor, hlines[l_cursor].clone()));
                                        l_cursor += 1;
                                    }
                                    let pair_len = removed.len().max(added.len());
                                    for p in 0..pair_len {
                                        indexed_pairs.push((
                                            removed.get(p).cloned(),
                                            added.get(p).cloned(),
                                        ));
                                    }
                                }
                                review::DiffLineKind::Added => {
                                    indexed_pairs.push((
                                        None,
                                        Some((l_cursor, hlines[l_cursor].clone())),
                                    ));
                                    l_cursor += 1;
                                }
                            }
                        }
                        let built = indexed_pairs
                            .into_iter()
                            .map(|(left_pair, right_pair)| {
                                let (word_left, word_right) = match (&left_pair, &right_pair) {
                                    (Some((_, l)), Some((_, r)))
                                        if l.kind == review::DiffLineKind::Removed
                                            && r.kind == review::DiffLineKind::Added =>
                                    {
                                        review::compute_word_diff_ranges(&l.text, &r.text)
                                    }
                                    _ => (None, None),
                                };
                                let build_half = |pair_opt: Option<(usize, review::DiffLine)>,
                                                  word_opt: Option<std::ops::Range<usize>>| {
                                    pair_opt.map(|(hunk_line_idx, line)| {
                                        let line_num =
                                            line.new_line.or(line.old_line).unwrap_or(0);
                                        let (bg_rgba, word_bg_rgba, prefix, prefix_color) =
                                            match line.kind {
                                                review::DiffLineKind::Added => {
                                                    (0x16a34a20, 0x16a34a48, "+", colors.accent_green)
                                                }
                                                review::DiffLineKind::Removed => (
                                                    0xe0313120,
                                                    0xe0313148,
                                                    "-",
                                                    colors.workflow_error,
                                                ),
                                                review::DiffLineKind::Context => {
                                                    (0x00000000, 0x00000000, " ", colors.text_primary)
                                                }
                                            };
                                        let content = syntax_and_word_line_to_styled(
                                            &selected_file,
                                            line.text,
                                            dark,
                                            word_opt,
                                            word_bg_rgba,
                                        );
                                        CachedSplitHalf {
                                            line_num,
                                            hunk_line_idx,
                                            bg_rgba,
                                            prefix,
                                            prefix_color,
                                            content,
                                        }
                                    })
                                };
                                CachedSplitRow {
                                    left: build_half(left_pair, word_left),
                                    right: build_half(right_pair, word_right),
                                }
                            })
                            .collect();
                        CachedHunkRows::Split(built)
                    } else {
                        let mut paired_words: Vec<Option<std::ops::Range<usize>>> =
                            vec![None; hunk.lines.len()];
                        for idx in 0..hunk.lines.len().saturating_sub(1) {
                            if hunk.lines[idx].kind == review::DiffLineKind::Removed
                                && hunk.lines[idx + 1].kind == review::DiffLineKind::Added
                                && paired_words[idx].is_none()
                                && paired_words[idx + 1].is_none()
                            {
                                let (lw, rw) = review::compute_word_diff_ranges(
                                    &hunk.lines[idx].text,
                                    &hunk.lines[idx + 1].text,
                                );
                                paired_words[idx] = lw;
                                paired_words[idx + 1] = rw;
                            }
                        }
                        let built = hunk
                            .lines
                            .into_iter()
                            .zip(paired_words)
                            .map(|(line, word_opt)| {
                                let line_num = line.new_line.or(line.old_line).unwrap_or(0);
                                let (bg_rgba, word_bg_rgba, prefix, prefix_color) = match line.kind
                                {
                                    review::DiffLineKind::Added => {
                                        (0x16a34a20, 0x16a34a48, "+", colors.accent_green)
                                    }
                                    review::DiffLineKind::Removed => {
                                        (0xe0313120, 0xe0313148, "-", colors.workflow_error)
                                    }
                                    review::DiffLineKind::Context => {
                                        (0x00000000, 0x00000000, " ", colors.text_primary)
                                    }
                                };
                                let content = syntax_and_word_line_to_styled(
                                    &selected_file,
                                    line.text,
                                    dark,
                                    word_opt,
                                    word_bg_rgba,
                                );
                                CachedUnifiedLine {
                                    line_num,
                                    bg_rgba,
                                    prefix,
                                    prefix_color,
                                    content,
                                }
                            })
                            .collect();
                        CachedHunkRows::Unified(built)
                    };
                    CachedDiffHunk {
                        header: hunk.header.into(),
                        rows,
                    }
                })
                .collect();
            let diff_hash = {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                self.review.diff.hash(&mut hasher);
                selected_file.hash(&mut hasher);
                split_view.hash(&mut hasher);
                dark.hash(&mut hasher);
                hasher.finish()
            };
            *self.caches.review_diff_cache.borrow_mut() = Some(CachedReviewDiff {
                diff_version: self.review.diff_version,
                diff_len: self.review.diff.len(),
                diff_hash,
                selected_file: selected_file.clone(),
                is_untracked,
                dark,
                split_view,
                text_primary: colors.text_primary,
                accent_green: colors.accent_green,
                workflow_error: colors.workflow_error,
                hunks: std::sync::Arc::new(hunks),
            });
        }

        let cache_guard = self.caches.review_diff_cache.borrow();
        let cached = cache_guard.as_ref().expect("review diff cache populated");
        if cached.hunks.is_empty() {
            return container
                .p_3()
                .overflow_y_scroll()
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(self.code_text_px())
                .line_height(px((f32::from(self.code_text_px()) * 1.46).round()))
                .text_color(rgb(colors.text_primary))
                .child(gpui_kit::base::SelectableText::new(
                    "review-text",
                    self.review.diff.clone(),
                ))
                .into_any_element();
        }

        let hunks_arc = cached.hunks.clone();
        let diff_hash = cached.diff_hash;
        drop(cache_guard);

        let rows_sig = compute_flat_review_rows_sig(
            diff_hash,
            &selected_file,
            &self.review.comments,
            self.review_ui.review_comment_target.as_ref(),
        );
        let cached_flat = self
            .caches
            .review_flat_rows_cache
            .borrow()
            .as_ref()
            .filter(|c| c.sig == rows_sig)
            .map(|c| std::sync::Arc::clone(&c.rows));
        let flat_rows = if let Some(rows) = cached_flat {
            rows
        } else {
            let mut comments_by_line: std::collections::HashMap<
                usize,
                Vec<&review::ReviewComment>,
            > = std::collections::HashMap::new();
            for comment in &self.review.comments {
                if comment.file_path == selected_file {
                    comments_by_line
                        .entry(comment.line_number)
                        .or_default()
                        .push(comment);
                }
            }
            let target_line =
                self.review_ui
                    .review_comment_target
                    .as_ref()
                    .and_then(|(file, line)| {
                        if file == &selected_file {
                            Some(*line)
                        } else {
                            None
                        }
                    });

            let mut built_rows: Vec<FlatReviewRow> = Vec::new();
            for (hunk_idx, hunk) in hunks_arc.iter().enumerate() {
                built_rows.push(FlatReviewRow::HunkHeader { hunk_idx });
                match &hunk.rows {
                    CachedHunkRows::Split(split_rows) => {
                        for (row_idx, srow) in split_rows.iter().enumerate() {
                            built_rows.push(FlatReviewRow::SplitRow { hunk_idx, row_idx });
                            let mut row_lines = Vec::new();
                            let mut anchor_line_idx = 0usize;
                            if let Some(ref r) = srow.right {
                                if r.line_num > 0 {
                                    row_lines.push(r.line_num);
                                    anchor_line_idx = r.hunk_line_idx;
                                }
                            }
                            if let Some(ref l) = srow.left {
                                if l.line_num > 0 && !row_lines.contains(&l.line_num) {
                                    row_lines.push(l.line_num);
                                    if row_lines.len() == 1 {
                                        anchor_line_idx = l.hunk_line_idx;
                                    }
                                }
                            }
                            for lnum in row_lines {
                                if let Some(line_comments) = comments_by_line.get(&lnum) {
                                    for comment in line_comments {
                                        built_rows.push(FlatReviewRow::Comment {
                                            comment: (*comment).clone(),
                                        });
                                    }
                                }
                                if target_line == Some(lnum) {
                                    built_rows.push(FlatReviewRow::CommentComposer {
                                        hunk_idx,
                                        line_idx: anchor_line_idx,
                                    });
                                }
                            }
                        }
                    }
                    CachedHunkRows::Unified(lines) => {
                        for (line_idx, line) in lines.iter().enumerate() {
                            let line_num = line.line_num;
                            built_rows.push(FlatReviewRow::UnifiedLine { hunk_idx, line_idx });
                            if let Some(line_comments) = comments_by_line.get(&line_num) {
                                for comment in line_comments {
                                    built_rows.push(FlatReviewRow::Comment {
                                        comment: (*comment).clone(),
                                    });
                                }
                            }
                            if target_line == Some(line_num) {
                                built_rows
                                    .push(FlatReviewRow::CommentComposer { hunk_idx, line_idx });
                            }
                        }
                    }
                }
            }
            let built_arc = std::sync::Arc::new(built_rows);
            *self.caches.review_flat_rows_cache.borrow_mut() = Some(CachedFlatReviewRows {
                sig: rows_sig,
                rows: std::sync::Arc::clone(&built_arc),
            });
            built_arc
        };

        let list_sig = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            rows_sig.hash(&mut hasher);
            flat_rows.len().hash(&mut hasher);
            hasher.finish()
        };
        if self.scroll_ui.review_diff_list_sig.get() != list_sig {
            self.scroll_ui.review_diff_list_sig.set(list_sig);
            self.scroll_ui.review_diff_list.reset(flat_rows.len());
        }

        let app_entity = cx.entity();
        let colors_copy = *colors;
        let mode = self.review.mode;
        let busy = self.review_ui.review_action_busy;
        let mono_font = cx.theme().mono_font_family.clone();
        let diff_code_px = self.code_text_px();
        let split_line_h = px((f32::from(diff_code_px) * 1.42).round());
        let unified_line_h = px((f32::from(diff_code_px) * 1.48).round());
        let highlight_line = self.review_ui.review_highlight_line.clone();
        let comment_input = self.review_ui.review_comment_input.clone();
        let stage_lbl: SharedString = self.tr("暂存块", "Stage").into();
        let discard_lbl: SharedString = self.tr("丢弃", "Discard").into();
        let unstage_lbl: SharedString = self.tr("取消暂存", "Unstage").into();
        let add_comment_tip: SharedString = self.tr("添加行内评论", "Add inline comment").into();
        let del_comment_tip: SharedString = self.tr("删除评论", "Delete comment").into();
        let add_lbl: SharedString = self.tr("添加", "Add").into();
        let cancel_lbl: SharedString = self.tr("取消", "Cancel").into();
        let selected_file_clone = selected_file.clone();
        let active_hunk_idx = self.review.active_hunk_index;
        let diff_word_wrap = self.preferences.diff_word_wrap;
        let copy_hunk_lbl: SharedString = self.tr("复制", "Copy").into();
        let ide_hunk_lbl: SharedString = "IDE ↗".into();
        let ai_hunk_lbl: SharedString = "AI".into();

        let virtual_list = gpui::list(
            self.scroll_ui.review_diff_list.clone(),
            move |ix, _window, _cx| {
                let row = &flat_rows[ix];
                match row {
                    FlatReviewRow::HunkHeader { hunk_idx } => {
                        let hidx = *hunk_idx;
                        let header_text = hunks_arc[hidx].header.clone();
                        let hunk_target_line = header_text
                            .split('+')
                            .nth(1)
                            .and_then(|s| {
                                s.split([',', ' '])
                                    .next()
                                    .and_then(|n| n.parse::<usize>().ok())
                            })
                            .unwrap_or(1)
                            .max(1);
                        let hunk_rel_file = selected_file_clone.clone();
                        let is_active_hunk = hidx == active_hunk_idx;
                        let app_stage = app_entity.clone();
                        let app_discard = app_entity.clone();
                        let app_unstage = app_entity.clone();
                        let app_copy = app_entity.clone();
                        let app_ide = app_entity.clone();
                        let app_ai = app_entity.clone();
                        let c_lbl = copy_hunk_lbl.clone();
                        let ide_lbl = ide_hunk_lbl.clone();
                        let a_lbl = ai_hunk_lbl.clone();
                        div()
                            .w_full()
                            .pt(if hidx == 0 { px(0.) } else { px(8.) })
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded_t(px(6.))
                                    .bg(if is_active_hunk {
                                        rgba(0x3b82f624)
                                    } else {
                                        rgba(colors_copy.card_user_bg)
                                    })
                                    .border_1()
                                    .border_color(if is_active_hunk {
                                        rgba(0x3b82f6aa)
                                    } else {
                                        rgba(colors_copy.card_border)
                                    })
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono_font.clone())
                                            .text_size(px(11.))
                                            .text_color(rgba(colors_copy.foreground_subtle))
                                            .child(header_text),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .flex_shrink_0()
                                            .when(!hunk_rel_file.is_empty(), |row| {
                                                let rel_f = hunk_rel_file.clone();
                                                row.child(
                                                    Button::new(format!("hunk-open-ide-{hidx}"))
                                                        .ghost()
                                                        .small()
                                                        .h(px(20.))
                                                        .px(px(6.))
                                                        .child(ide_lbl.clone())
                                                        .on_click(move |_, _, cx| {
                                                            let target_rel = rel_f.clone();
                                                            app_ide.update(cx, |this, cx| {
                                                                this.open_path_line_in_ide(
                                                                    target_rel,
                                                                    hunk_target_line,
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                )
                                            })
                                            .child(
                                                Button::new(format!("hunk-copy-{hidx}"))
                                                    .ghost()
                                                    .small()
                                                    .h(px(20.))
                                                    .px(px(6.))
                                                    .child(c_lbl.clone())
                                                    .on_click(move |_, _, cx| {
                                                        app_copy.update(cx, |this, cx| {
                                                            this.copy_review_hunk_patch_action(
                                                                hidx, cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                            .child(
                                                Button::new(format!("hunk-ai-{hidx}"))
                                                    .ghost()
                                                    .small()
                                                    .h(px(20.))
                                                    .px(px(6.))
                                                    .child(a_lbl.clone())
                                                    .on_click(move |_, window, cx| {
                                                        app_ai.update(cx, |this, cx| {
                                                            this.explain_review_hunk_with_ai_action(
                                                            hidx, window, cx,
                                                        );
                                                        });
                                                    }),
                                            )
                                            .when(
                                                matches!(
                                                    mode,
                                                    review::ReviewMode::Unstaged
                                                        | review::ReviewMode::LastTurn
                                                ),
                                                |row| {
                                                    let app_s = app_stage.clone();
                                                    let app_d = app_discard.clone();
                                                    let s_lbl = stage_lbl.clone();
                                                    let d_lbl = discard_lbl.clone();
                                                    row.child(
                                                        Button::new(format!("hunk-stage-{hidx}"))
                                                            .ghost()
                                                            .small()
                                                            .h(px(20.))
                                                            .px(px(6.))
                                                            .disabled(busy)
                                                            .child(s_lbl)
                                                            .on_click(move |_, _, cx| {
                                                                app_s.update(cx, |this, cx| {
                                                                    this.apply_review_hunk(
                                                                        hidx, true, false, cx,
                                                                    );
                                                                });
                                                            }),
                                                    )
                                                    .child(
                                                        Button::new(format!("hunk-discard-{hidx}"))
                                                            .ghost()
                                                            .small()
                                                            .h(px(20.))
                                                            .px(px(6.))
                                                            .disabled(busy)
                                                            .child(d_lbl)
                                                            .on_click(move |_, _, cx| {
                                                                app_d.update(cx, |this, cx| {
                                                                    this.apply_review_hunk(
                                                                        hidx, false, true, cx,
                                                                    );
                                                                });
                                                            }),
                                                    )
                                                },
                                            )
                                            .when(mode == review::ReviewMode::Staged, |row| {
                                                let app_u = app_unstage.clone();
                                                let app_ds = app_discard.clone();
                                                let u_lbl = unstage_lbl.clone();
                                                let ds_lbl = discard_lbl.clone();
                                                row.child(
                                                    Button::new(format!("hunk-unstage-{hidx}"))
                                                        .ghost()
                                                        .small()
                                                        .h(px(20.))
                                                        .px(px(6.))
                                                        .disabled(busy)
                                                        .child(u_lbl)
                                                        .on_click(move |_, _, cx| {
                                                            app_u.update(cx, |this, cx| {
                                                                this.apply_review_hunk(
                                                                    hidx, true, true, cx,
                                                                );
                                                            });
                                                        }),
                                                )
                                                .child(
                                                    Button::new(format!(
                                                        "hunk-discard-staged-{hidx}"
                                                    ))
                                                    .ghost()
                                                    .small()
                                                    .h(px(20.))
                                                    .px(px(6.))
                                                    .disabled(busy)
                                                    .child(ds_lbl)
                                                    .on_click(move |_, _, cx| {
                                                        app_ds.update(cx, |this, cx| {
                                                            this.discard_staged_review_hunk(
                                                                hidx, cx,
                                                            );
                                                        });
                                                    }),
                                                )
                                            }),
                                    ),
                            )
                            .into_any_element()
                    }
                    FlatReviewRow::SplitRow { hunk_idx, row_idx } => {
                        let hidx = *hunk_idx;
                        let ridx = *row_idx;
                        let CachedHunkRows::Split(split_rows) = &hunks_arc[hidx].rows else {
                            return div().into_any_element();
                        };
                        let srow = &split_rows[ridx];
                        let render_half = |half_opt: Option<&CachedSplitHalf>, side_id: &str| {
                            let Some(half) = half_opt else {
                                return div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .bg(rgba(0x00000008))
                                    .into_any_element();
                            };
                            let line_num = half.line_num;
                            let lidx = half.hunk_line_idx;
                            let comment_file = selected_file_clone.clone();
                            let is_changed_half = half.prefix == "+" || half.prefix == "-";
                            let half_can_stage = is_changed_half
                                && !is_untracked
                                && matches!(
                                    mode,
                                    review::ReviewMode::Unstaged | review::ReviewMode::LastTurn
                                );
                            let half_can_unstage = is_changed_half
                                && !is_untracked
                                && mode == review::ReviewMode::Staged;
                            let app_comment = app_entity.clone();
                            let app_half_stage = app_entity.clone();
                            let app_half_discard = app_entity.clone();
                            div()
                                .id(format!("split-{hidx}-{ridx}-{side_id}"))
                                .h_flex()
                                .items_start()
                                .flex_1()
                                .min_w_0()
                                .px(px(4.))
                                .py(px(1.))
                                .bg(rgba(half.bg_rgba))
                                .font_family(mono_font.clone())
                                .text_size(diff_code_px)
                                .line_height(split_line_h)
                                .child(
                                    Button::new(format!("split-comment-{hidx}-{ridx}-{side_id}"))
                                        .ghost()
                                        .small()
                                        .w(px(30.))
                                        .h(px(18.))
                                        .p_0()
                                        .flex_shrink_0()
                                        .tooltip(add_comment_tip.clone())
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(colors_copy.foreground_subtlest))
                                                .child(format!("{line_num:>3}")),
                                        )
                                        .on_click(move |_, window, cx| {
                                            app_comment.update(cx, |this, cx| {
                                                this.open_review_comment_composer(
                                                    comment_file.clone(),
                                                    line_num,
                                                    window,
                                                    cx,
                                                );
                                            });
                                        }),
                                )
                                .when(half_can_stage, |row| {
                                    let app_s = app_half_stage.clone();
                                    let app_d = app_half_discard.clone();
                                    row.child(
                                        Button::new(format!("split-stage-{hidx}-{ridx}-{side_id}"))
                                            .ghost()
                                            .xsmall()
                                            .w(px(15.))
                                            .h(px(18.))
                                            .p_0()
                                            .disabled(busy)
                                            .tooltip("Stage line")
                                            .child("+")
                                            .on_click(move |_, _, cx| {
                                                app_s.update(cx, |this, cx| {
                                                    this.apply_review_diff_line(
                                                        hidx, lidx, true, false, cx,
                                                    );
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new(format!(
                                            "split-discard-{hidx}-{ridx}-{side_id}"
                                        ))
                                        .ghost()
                                        .xsmall()
                                        .w(px(15.))
                                        .h(px(18.))
                                        .p_0()
                                        .disabled(busy)
                                        .tooltip("Discard line")
                                        .child("↩")
                                        .on_click(
                                            move |_, _, cx| {
                                                app_d.update(cx, |this, cx| {
                                                    this.apply_review_diff_line(
                                                        hidx, lidx, false, true, cx,
                                                    );
                                                });
                                            },
                                        ),
                                    )
                                })
                                .when(half_can_unstage, |row| {
                                    let app_u = app_half_stage.clone();
                                    row.child(
                                        Button::new(format!(
                                            "split-unstage-{hidx}-{ridx}-{side_id}"
                                        ))
                                        .ghost()
                                        .xsmall()
                                        .w(px(15.))
                                        .h(px(18.))
                                        .p_0()
                                        .disabled(busy)
                                        .tooltip("Unstage line")
                                        .child("-")
                                        .on_click(
                                            move |_, _, cx| {
                                                app_u.update(cx, |this, cx| {
                                                    this.apply_review_diff_line(
                                                        hidx, lidx, true, true, cx,
                                                    );
                                                });
                                            },
                                        ),
                                    )
                                })
                                .child(
                                    div()
                                        .w(px(11.))
                                        .flex_shrink_0()
                                        .text_color(rgb(half.prefix_color))
                                        .child(half.prefix),
                                )
                                .child(render_cached_styled_line(
                                    &half.content,
                                    colors_copy.text_primary,
                                    diff_word_wrap,
                                ))
                                .into_any_element()
                        };
                        div()
                            .h_flex()
                            .w_full()
                            .border_x_1()
                            .border_b_1()
                            .border_color(rgba(colors_copy.card_border))
                            .child(render_half(srow.left.as_ref(), "L"))
                            .child(div().w(px(1.)).bg(rgba(colors_copy.card_border)))
                            .child(render_half(srow.right.as_ref(), "R"))
                            .into_any_element()
                    }
                    FlatReviewRow::UnifiedLine { hunk_idx, line_idx } => {
                        let hidx = *hunk_idx;
                        let lidx = *line_idx;
                        let CachedHunkRows::Unified(lines) = &hunks_arc[hidx].rows else {
                            return div().into_any_element();
                        };
                        let line = &lines[lidx];
                        let line_num = line.line_num;
                        let comment_file = selected_file_clone.clone();
                        let is_highlighted = highlight_line
                            .as_ref()
                            .is_some_and(|(f, l)| f == &selected_file_clone && *l == line_num);
                        let is_changed_line = line.prefix == "+" || line.prefix == "-";
                        let line_can_stage = is_changed_line
                            && !is_untracked
                            && matches!(
                                mode,
                                review::ReviewMode::Unstaged | review::ReviewMode::LastTurn
                            );
                        let line_can_unstage =
                            is_changed_line && !is_untracked && mode == review::ReviewMode::Staged;
                        let app_comment = app_entity.clone();
                        let app_line_stage = app_entity.clone();
                        let app_line_discard = app_entity.clone();
                        div()
                            .id(format!("diff-line-{hidx}-{lidx}"))
                            .h_flex()
                            .items_start()
                            .w_full()
                            .px(px(6.))
                            .py(px(1.))
                            .border_x_1()
                            .border_color(rgba(colors_copy.card_border))
                            .bg(if is_highlighted {
                                rgba(0xf59e0b38)
                            } else {
                                rgba(line.bg_rgba)
                            })
                            .when(is_highlighted, |row| {
                                row.border_l_2().border_color(rgb(0xf59e0b))
                            })
                            .font_family(mono_font.clone())
                            .text_size(diff_code_px)
                            .line_height(unified_line_h)
                            .child(
                                Button::new(format!("diff-comment-btn-{hidx}-{lidx}"))
                                    .ghost()
                                    .small()
                                    .w(px(34.))
                                    .h(px(18.))
                                    .p_0()
                                    .flex_shrink_0()
                                    .tooltip(add_comment_tip.clone())
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgba(colors_copy.foreground_subtlest))
                                            .child(format!("{line_num:>3}")),
                                    )
                                    .on_click(move |_, window, cx| {
                                        app_comment.update(cx, |this, cx| {
                                            this.open_review_comment_composer(
                                                comment_file.clone(),
                                                line_num,
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                            )
                            .when(line_can_stage, |row| {
                                let app_s = app_line_stage.clone();
                                let app_d = app_line_discard.clone();
                                row.child(
                                    Button::new(format!("line-stage-{hidx}-{lidx}"))
                                        .ghost()
                                        .xsmall()
                                        .w(px(16.))
                                        .h(px(18.))
                                        .p_0()
                                        .disabled(busy)
                                        .tooltip("Stage line")
                                        .child("+")
                                        .on_click(move |_, _, cx| {
                                            app_s.update(cx, |this, cx| {
                                                this.apply_review_diff_line(
                                                    hidx, lidx, true, false, cx,
                                                );
                                            });
                                        }),
                                )
                                .child(
                                    Button::new(format!("line-discard-{hidx}-{lidx}"))
                                        .ghost()
                                        .xsmall()
                                        .w(px(16.))
                                        .h(px(18.))
                                        .p_0()
                                        .disabled(busy)
                                        .tooltip("Discard line")
                                        .child("↩")
                                        .on_click(move |_, _, cx| {
                                            app_d.update(cx, |this, cx| {
                                                this.apply_review_diff_line(
                                                    hidx, lidx, false, true, cx,
                                                );
                                            });
                                        }),
                                )
                            })
                            .when(line_can_unstage, |row| {
                                let app_u = app_line_stage.clone();
                                row.child(
                                    Button::new(format!("line-unstage-{hidx}-{lidx}"))
                                        .ghost()
                                        .xsmall()
                                        .w(px(16.))
                                        .h(px(18.))
                                        .p_0()
                                        .disabled(busy)
                                        .tooltip("Unstage line")
                                        .child("-")
                                        .on_click(move |_, _, cx| {
                                            app_u.update(cx, |this, cx| {
                                                this.apply_review_diff_line(
                                                    hidx, lidx, true, true, cx,
                                                );
                                            });
                                        }),
                                )
                            })
                            .child(
                                div()
                                    .w(px(14.))
                                    .flex_shrink_0()
                                    .text_color(rgb(line.prefix_color))
                                    .child(line.prefix),
                            )
                            .child(render_cached_styled_line(
                                &line.content,
                                colors_copy.text_primary,
                                diff_word_wrap,
                            ))
                            .into_any_element()
                    }
                    FlatReviewRow::Comment { comment } => {
                        let remove_id = comment.id.clone();
                        let body = comment.body.clone();
                        let cid = comment.id.clone();
                        let app_del = app_entity.clone();
                        div()
                            .w_full()
                            .border_x_1()
                            .border_color(rgba(colors_copy.card_border))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .mx(px(8.))
                                    .my(px(2.))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgb(colors_copy.link))
                                    .bg(rgb(colors_copy.card_bg))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(12.))
                                            .text_color(rgb(colors_copy.text_primary))
                                            .child(body),
                                    )
                                    .child(
                                        icon_button(
                                            format!("rm-comment-{cid}"),
                                            del_comment_tip.clone(),
                                            Glyph::X,
                                        )
                                        .on_click(
                                            move |_, _, cx| {
                                                app_del.update(cx, |this, cx| {
                                                    this.remove_review_comment(&remove_id, cx);
                                                });
                                            },
                                        ),
                                    ),
                            )
                            .into_any_element()
                    }
                    FlatReviewRow::CommentComposer { hunk_idx, line_idx } => {
                        let hidx = *hunk_idx;
                        let lidx = *line_idx;
                        let app_save = app_entity.clone();
                        let app_cancel = app_entity.clone();
                        div()
                            .w_full()
                            .border_x_1()
                            .border_color(rgba(colors_copy.card_border))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .mx(px(8.))
                                    .my(px(4.))
                                    .child(
                                        div().flex_1().child(Input::new(&comment_input).h(px(28.))),
                                    )
                                    .child(
                                        Button::new(format!("save-comment-{hidx}-{lidx}"))
                                            .primary()
                                            .small()
                                            .child(add_lbl.clone())
                                            .on_click(move |_, window, cx| {
                                                app_save.update(cx, |this, cx| {
                                                    this.submit_review_comment(window, cx);
                                                });
                                            }),
                                    )
                                    .child(
                                        Button::new(format!("cancel-comment-{hidx}-{lidx}"))
                                            .ghost()
                                            .small()
                                            .child(cancel_lbl.clone())
                                            .on_click(move |_, _, cx| {
                                                app_cancel.update(cx, |this, cx| {
                                                    this.review_ui.review_comment_target = None;
                                                    cx.notify();
                                                });
                                            }),
                                    ),
                            )
                            .into_any_element()
                    }
                }
            },
        )
        .flex_1()
        .min_h_0()
        .h_full()
        .w_full()
        .p_2();

        container.child(virtual_list).into_any_element()
    }

    pub(crate) fn create_review_pr(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.review_action_busy {
            return;
        }
        let title = self
            .review_ui
            .review_pr_title_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let body_note = self
            .aux_ui
            .session_linked_issues
            .get(&self.session.id)
            .map(|n| format!("Closes #{n}"))
            .unwrap_or_default();
        if self.remote_sandbox_plugin_enabled() {
            if let Some(sid) = self.session.remote_sandbox_id.clone() {
                if let Ok(client) = self.current_remote_sandbox_client(cx) {
                    self.review_ui.review_action_busy = true;
                    self.review_ui.review_action_notice.clear();
                    let body_arg = body_note.clone();
                    let worker = self
                        .runtime
                        .spawn(async move { client.git_create_pr(&sid, &title, &body_arg).await });
                    cx.spawn(async move |this, cx| {
                        let res = worker.await;
                        let _ = this.update(cx, |this, cx| {
                            this.review_ui.review_action_busy = false;
                            match res {
                                Ok(Ok(url)) => {
                                    this.review_ui.review_action_notice =
                                        format!("Remote PR: {url}");
                                }
                                Ok(Err(err)) => {
                                    this.review_ui.review_action_notice = err.to_string()
                                }
                                Err(err) => this.review_ui.review_action_notice = err.to_string(),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                    cx.notify();
                    return;
                }
            }
        }
        self.review_ui.review_action_busy = true;
        self.review_ui.review_action_notice.clear();
        let workspace = self.active_scoped_review_repo_dir();
        let worker = self.runtime.spawn(async move {
            review::create_pull_request(&workspace, &title, &body_note).await
        });
        cx.spawn(async move |this, cx| {
            let res = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.review_ui.review_action_busy = false;
                match res {
                    Ok(Ok(url)) => {
                        this.review_ui.review_action_notice = if url.is_empty() {
                            this.tr("PR 创建成功", "Pull Request created").into()
                        } else {
                            format!("PR: {url}")
                        };
                    }
                    Ok(Err(err)) => this.review_ui.review_action_notice = err.to_string(),
                    Err(err) => this.review_ui.review_action_notice = err.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
