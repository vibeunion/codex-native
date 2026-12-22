use super::*;

impl PiDesktopApp {
    pub(crate) fn file_summary_panel(
        &self,
        message_id: &str,
        changes: &crate::task_state::TurnFileChanges,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = crate::file_summary::disclosure_key(&self.session.id, message_id);
        let open = self.transcript_ui.expanded_tools.contains(&key);
        let focus = window
            .use_keyed_state(
                ElementId::Name(format!("{key}:focus").into()),
                cx,
                |_, cx| cx.focus_handle().tab_stop(true),
            )
            .read(cx)
            .clone();
        let count = changes.files_count();
        let focus_border: Hsla = rgba(c.dock_border_active).into();
        let focus_surface = rgb(c.card_bg);
        let additions = changes.total_additions();
        let deletions = changes.total_deletions();
        let mid_owned = key.clone();
        let (_, chevron_radians) = disclosure_motion(
            DisclosureMotionOptions {
                id: format!("{key}:chevron").into(),
                revealed: true,
                expanded: open,
                reduced_motion: self.preferences.reduced_motion,
                duration_ms: 150,
                ease: [0.4, 0., 0.2, 1.],
            },
            window,
            cx,
        );

        let count_label = if count == 1 {
            self.tr("1 个文件已修改", "1 file changed").to_string()
        } else {
            format!("{} {}", count, self.tr("个文件已修改", "files changed"))
        };

        div()
            .id(ElementId::Name(
                format!("file-summary-{}", message_id).into(),
            ))
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(rgba(c.settings_border))
            .bg(rgb(c.card_bg))
            .overflow_hidden()
            .child(
                div()
                    .id(ElementId::Name(
                        format!("file-summary-header-{}", message_id).into(),
                    ))
                    .h(px(40.))
                    .px_2()
                    .h_flex()
                    .items_center()
                    .gap_3()
                    .hover(|s| s.bg(rgba(c.selected)))
                    .child(
                        div()
                            .id(ElementId::Name(format!("{key}:trigger").into()))
                            .track_focus(&focus)
                            .role(Role::Button)
                            .aria_label(self.tr("展开或收起文件摘要", "Toggle changed files"))
                            .aria_expanded(open)
                            .h_full()
                            .flex_1()
                            .px_1()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .cursor_pointer()
                            .focus_visible(move |style| {
                                style.bg(focus_surface).shadow(vec![BoxShadow::new(
                                    px(0.),
                                    px(0.),
                                    focus_border,
                                )
                                .blur_radius(px(0.))
                                .spread_radius(px(2.))])
                            })
                            .on_click(cx.listener({
                                let key = key.clone();
                                move |this, _, _, cx| {
                                    this.toggle_tool_expansion(&key);
                                    cx.stop_propagation();
                                    this.notify_transcript(cx);
                                }
                            }))
                            .child(
                                Icon::new(Glyph::ChevronRight)
                                    .size(px(14.))
                                    .flex_shrink_0()
                                    .text_color(rgba(c.foreground_subtlest))
                                    .rotate(gpui::radians(chevron_radians)),
                            )
                            .child(
                                div()
                                    .font_medium()
                                    .min_w_0()
                                    .text_size(self.ui_text(14.))
                                    .line_height(relative(1.5))
                                    .text_color(rgb(c.text_primary))
                                    .truncate()
                                    .child(count_label),
                            )
                            .when_some(
                                additions.zip(deletions),
                                |trigger, (additions, deletions)| {
                                    trigger.child(
                                        crate::file_summary::layout::counts(self.ui_text(14.))
                                            .gap(px(4.))
                                            .child(crate::brand_icons::flip_metric_delta(
                                                &key,
                                                "+",
                                                additions,
                                                c.accent_green,
                                                self.ui_text(14.),
                                                self.preferences.reduced_motion,
                                            ))
                                            .child(crate::brand_icons::flip_metric_delta(
                                                &key,
                                                "-",
                                                deletions,
                                                c.workflow_error,
                                                self.ui_text(14.),
                                                self.preferences.reduced_motion,
                                            )),
                                    )
                                },
                            ),
                    )
                    .child({
                        let first_review_path = changes.items.first().map(|item| item.path.clone());
                        let task_state = self.task_states.get(&self.session.id);
                        let can_rewind = task_state.is_some_and(|s| s.can_rewind_turn(message_id));
                        let rewound = task_state.is_some_and(|s| s.is_turn_rewound(message_id));
                        let undo_el = if can_rewind {
                            let turn_id_for_rewind = message_id.to_string();
                            crate::file_summary::buttons::rewind_button(
                                ElementId::Name(format!("rewind-{}", mid_owned).into()),
                                self.tr("撤销", "Undo"),
                                self.tr("撤销本轮文件修改", "Undo file changes from this turn"),
                                self.ui_text(14.),
                                c,
                                self.is_executing,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.rewind_turn_files(&turn_id_for_rewind, cx);
                                },
                            ))
                        } else {
                            let label = if rewound {
                                self.tr("已撤销", "Undone")
                            } else {
                                self.tr("撤销", "Undo")
                            };
                            let accessible = if rewound {
                                self.tr("已撤销本轮变更", "Changes already undone")
                            } else {
                                self.tr("撤销（暂不可用）", "Undo (unavailable)")
                            };
                            crate::file_summary::buttons::unavailable_rewind_button(
                                ElementId::Name(format!("rewind-{}", mid_owned).into()),
                                label,
                                accessible,
                                self.ui_text(14.),
                                c,
                            )
                        };
                        let review_hdr_btn = crate::file_summary::buttons::review_button(
                            ElementId::Name(format!("review-turn-{}", mid_owned).into()),
                            self.tr("审查", "Review"),
                            self.ui_text(14.),
                            c,
                        )
                        .accessibility_label(self.tr(
                            "在右侧审查面板查看本轮改动",
                            "Review changes in right panel",
                        ))
                        .on_click(cx.listener({
                            let turn_id = message_id.to_string();
                            move |this, _, window, cx| {
                                this.open_review_turn_file(
                                    turn_id.clone(),
                                    first_review_path.clone(),
                                    window,
                                    cx,
                                );
                            }
                        }));
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(undo_el)
                            .child(review_hdr_btn)
                    }),
            )
            .when(open, |panel| {
                let items = changes.items.clone();
                let turn_can_revert_file = self
                    .task_states
                    .get(&self.session.id)
                    .is_some_and(|s| s.can_rewind_turn(message_id));
                panel.child(
                    div()
                        .border_t_1()
                        .border_color(rgba(c.settings_border))
                        .v_flex()
                        .children(items.into_iter().enumerate().map(|(idx, item)| {
                            let open_path = item.path.clone();
                            let row_click_path = item.path.clone();
                            let row_turn_id = message_id.to_string();
                            let revert_path = item.path.clone();
                            let revert_turn_id = message_id.to_string();
                            let p = std::path::Path::new(&item.path);
                            let file_name = p
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or(&item.path)
                                .to_string();
                            let parent_dir = p
                                .parent()
                                .and_then(|s| s.to_str())
                                .unwrap_or("")
                                .to_string();

                            crate::file_summary::layout::file_surface(c).child(
                                crate::file_summary::layout::file_row(self.ui_text(14.), c)
                                    .child(
                                        div()
                                            .id(ElementId::Name(
                                                format!("file-row-open-{}-{}", mid_owned, idx)
                                                    .into(),
                                            ))
                                            .h_flex()
                                            .items_center()
                                            .gap_2()
                                            .flex_1()
                                            .min_w_0()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_review_turn_file(
                                                    row_turn_id.clone(),
                                                    Some(row_click_path.clone()),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                crate::file_summary::layout::file_label()
                                                    .child(crate::brand_icons::file_type_icon(
                                                        &open_path,
                                                        15.,
                                                        Theme::global(cx).is_dark(),
                                                    ))
                                                    .child(
                                                        div()
                                                            .font_medium()
                                                            .text_size(self.ui_text(14.))
                                                            .text_color(rgb(c.text_primary))
                                                            .min_w_0()
                                                            .truncate()
                                                            .child(file_name),
                                                    )
                                                    .when(!parent_dir.is_empty(), |d| {
                                                        d.child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(self.ui_text(14.))
                                                                .text_color(rgba(
                                                                    c.foreground_subtlest,
                                                                ))
                                                                .child(parent_dir),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                crate::file_summary::layout::counts(
                                                    self.ui_text(14.),
                                                )
                                                .font_features(crate::theme::tabular_nums())
                                                .gap(px(8.))
                                                .when_some(
                                                    item.additions.filter(|count| *count > 0),
                                                    |d, count| {
                                                        d.child(
                                                            div()
                                                                .text_color(rgb(c.accent_green))
                                                                .child(format!("+{count}")),
                                                        )
                                                    },
                                                )
                                                .when_some(
                                                    item.deletions.filter(|count| *count > 0),
                                                    |d, count| {
                                                        d.child(
                                                            div()
                                                                .text_color(rgb(c.workflow_error))
                                                                .child(format!("-{count}")),
                                                        )
                                                    },
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .when(turn_can_revert_file && !self.is_executing, |row| {
                                                let tid = revert_turn_id.clone();
                                                let fp = revert_path.clone();
                                                row.child(
                                                    Button::new(format!(
                                                        "revert-file-{}-{}",
                                                        mid_owned, idx
                                                    ))
                                                    .ghost()
                                                    .xsmall()
                                                    .tooltip(self.tr("仅回滚此文件", "Revert only this file"))
                                                    .child(self.tr("回滚", "Revert"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.revert_single_checkpoint_file_action(
                                                            tid.clone(),
                                                            fp.clone(),
                                                            cx,
                                                        );
                                                    })),
                                                )
                                            })
                                            .child(
                                                crate::file_summary::buttons::review_button(
                                                    ElementId::Name(
                                                        format!("review-file-{}-{}", mid_owned, idx).into(),
                                                    ),
                                                    self.tr("审查", "Review"),
                                                    self.ui_text(14.),
                                                    c,
                                                )
                                                .accessibility_label(format!(
                                                    "{} {}",
                                                    self.tr("审查", "Review"),
                                                    open_path
                                                ))
                                                .tooltip(open_path.clone())
                                                .on_click(
                                                    cx.listener({
                                                        let target_path = open_path;
                                                        let mid_for_review = mid_owned.clone();
                                                        move |this, _, window, cx| {
                                                            this.open_review_turn_file(
                                                                mid_for_review.clone(),
                                                                Some(target_path.clone()),
                                                                window,
                                                                cx,
                                                            );
                                                        }
                                                    }),
                                                ),
                                            ),
                                    ),
                            )
                        })),
                )
            })
            .into_any_element()
    }

    pub(super) fn command_palette_overlay(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = self.palette_items(cx);
        let selected_idx = if items.is_empty() {
            0
        } else {
            self.overlay_ui.palette_selected.min(items.len() - 1)
        };
        div()
            .id("command-palette-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000066))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(80.))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_command_palette(window, cx);
            }))
            .child(
                div()
                    .id("command-palette-card")
                    .w(px(580.))
                    .max_w(px(640.))
                    .max_h(px(480.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.panel_bg))
                    .shadow_xl()
                    .v_flex()
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(Glyph::Search).size(px(15.)))
                            .child(
                                div().flex_1().child(
                                    Input::new(&self.overlay_ui.palette_query)
                                        .cleanable(true)
                                        .h(px(34.)),
                                ),
                            )
                            .child(icon_button("close-palette", "Esc", Glyph::X).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.close_command_palette(window, cx);
                                }),
                            )),
                    )
                    .child(
                        div()
                            .id("command-palette-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .v_flex()
                            .gap_1()
                            .when(items.is_empty(), |col| {
                                col.child(
                                    div()
                                        .p_4()
                                        .text_size(self.ui_text(13.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr("没有匹配的结果", "No matching items")),
                                )
                            })
                            .children(items.iter().enumerate().map(|(idx, item)| {
                                let chosen = item.clone();
                                let is_sel = idx == selected_idx;
                                Button::new(format!("pal-item-{idx}-{}", item.id))
                                    .ghost()
                                    .small()
                                    .w_full()
                                    .h(px(44.))
                                    .px(px(10.))
                                    .rounded(px(8.))
                                    .selected(is_sel)
                                    .justify_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .v_flex()
                                                    .child(
                                                        div()
                                                            .text_size(self.ui_text(13.))
                                                            .font_medium()
                                                            .truncate()
                                                            .child(item.title.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(self.ui_text(11.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .truncate()
                                                            .child(item.subtitle.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded(px(6.))
                                                    .bg(rgba(c.card_user_bg))
                                                    .text_size(px(10.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(item.badge.clone()),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_palette_item(chosen.clone(), window, cx);
                                    }))
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn shortcuts_modal_overlay(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self
            .aux_ui
            .shortcuts_filter_input
            .read(cx)
            .value()
            .to_string();
        let rows = self.shortcut_cheatsheet_rows(&query);
        div()
            .id("shortcuts-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000066))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(72.))
            .on_click(cx.listener(|this, _, window, cx| {
                this.aux_ui.shortcuts_modal_open = false;
                this.focus_composer(window, cx);
                cx.notify();
            }))
            .child(
                div()
                    .id("shortcuts-modal-card")
                    .w(px(560.))
                    .max_w(px(620.))
                    .max_h(px(480.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(rgba(c.card_border))
                    .bg(rgb(c.panel_bg))
                    .shadow_xl()
                    .v_flex()
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .text_color(rgb(c.text_primary))
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("快捷键速查", "Keyboard Shortcuts"),
                                        crate::ui_primitives::shortcut_label("⌘/", "Ctrl+/")
                                    )),
                            )
                            .child(
                                div().flex_1().child(
                                    Input::new(&self.aux_ui.shortcuts_filter_input).h(px(28.)),
                                ),
                            )
                            .child(
                                Button::new("shortcuts-reset-defaults-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("恢复默认", "Reset Defaults"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reset_shortcut_overrides(window, cx);
                                    })),
                            )
                            .child(
                                icon_button("close-shortcuts-modal", "Esc", Glyph::X).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.aux_ui.shortcuts_modal_open = false;
                                        this.focus_composer(window, cx);
                                        cx.notify();
                                    }),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id("shortcuts-modal-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_3()
                            .v_flex()
                            .gap(px(4.))
                            .children(rows.into_iter().map(|(cat, lbl, combo)| {
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .px_2()
                                    .py(px(5.))
                                    .rounded(px(6.))
                                    .bg(rgba(c.card_user_bg))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(cat),
                                            )
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(12.5))
                                                    .text_color(rgb(c.text_primary))
                                                    .child(lbl),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgb(c.shortcut_bg))
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(11.))
                                            .text_color(rgb(c.shortcut_foreground))
                                            .child(combo),
                                    )
                            })),
                    ),
            )
            .into_any_element()
    }
}
