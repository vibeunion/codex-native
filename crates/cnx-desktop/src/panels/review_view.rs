use super::*;
use crate::ui_state::{PinnedInspectorTab, PinnedInspectorTarget};

impl PiDesktopApp {
    pub(crate) fn review_view_with_window(
        &self,
        window: Option<&gpui::Window>,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let raw_query = self.review_ui.review_search.read(cx).value();
        let files: Vec<&str> = if raw_query.is_empty() {
            self.review.files.iter().map(String::as_str).collect()
        } else {
            let query = raw_query.to_lowercase();
            self.review
                .files
                .iter()
                .map(String::as_str)
                .filter(|path| cnx_protocol::util::contains_ignore_case(path, &query))
                .collect()
        };
        let state = review_panel_state(
            self.review.loading,
            self.review.error.is_some(),
            files.len(),
        );
        let is_diff_tab = self.overlay_ui.right_panel_tab == RightPanelTab::Diff;
        let is_detached = self.review_ui.side_pane_detached;
        let show_docked_caption_controls = window.is_some_and(|win| {
            !is_detached
                && !crate::ui_primitives::review_uses_single_column(win.viewport_size().width)
        });
        let branch_label = if self.review.active_branch.is_empty() {
            "git".to_string()
        } else {
            self.review.active_branch.clone()
        };

        let header = div()
            .id("side-pane-island-header")
            .h_flex()
            .items_center()
            .h(px(48.))
            .pl_3()
            .when(!show_docked_caption_controls, |hdr| hdr.pr_3())
            .when(!is_detached, |hdr| {
                hdr.window_control_area(gpui::WindowControlArea::Drag)
            })
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .gap_1p5()
            .child(
                div()
                    .text_size(self.ui_text(14.))
                    .font_semibold()
                    .text_color(rgb(colors.text_primary))
                    .truncate()
                    .child(self.active_right_panel_title()),
            )
            .when(is_diff_tab && !self.review.branches.is_empty(), |row| {
                let branches = self.review.branches.clone();
                let active_branch = self.review.active_branch.clone();
                let app = cx.entity().downgrade();
                row.child(
                    Button::new("review-branch-picker")
                        .ghost()
                        .small()
                        .h(px(26.))
                        .px(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .rounded(px(6.))
                        .disabled(self.review_ui.review_action_busy)
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(12.))
                                .text_color(rgba(colors.foreground_subtle))
                                .max_w(px(136.))
                                .child(Icon::new(Glyph::GitBranch).size(px(11.5)).flex_shrink_0())
                                .child(div().truncate().child(branch_label.clone()))
                                .child(Icon::new(Glyph::ChevronDown).size(px(11.5))),
                        )
                        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                            for b in &branches {
                                let b_name = b.clone();
                                let app = app.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(b_name.clone())
                                        .checked(active_branch == b_name)
                                        .on_click(move |_, _, cx| {
                                            let b_name = b_name.clone();
                                            let _ = app.update(cx, |this, cx| {
                                                this.switch_review_branch(b_name, cx);
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                )
            })
            .when_some(
                self.review
                    .upstream_sync
                    .clone()
                    .filter(|s| is_diff_tab && (s.ahead > 0 || s.behind > 0)),
                |row, sync| {
                    row.child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(999.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .bg(rgba(colors.card_user_bg))
                            .text_size(px(10.5))
                            .text_color(if sync.behind > 0 {
                                rgb(colors.workflow_error)
                            } else {
                                rgb(colors.accent_green)
                            })
                            .child(format!("↑{} ↓{}", sync.ahead, sync.behind)),
                    )
                },
            )
            .child(div().flex_1())
            .when(is_diff_tab, |row| {
                row.child(self.review_diff_options_menu(cx)).child(
                    icon_button(
                        "refresh-review",
                        self.tr("刷新", "Refresh"),
                        Glyph::RefreshCw,
                    )
                    .disabled(self.review.loading)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_review(cx))),
                )
            })
            .child(
                icon_button(
                    "pin-inspector-surface",
                    self.tr(
                        "固定当前视图为多实例标签",
                        "Pin current view to inspector tab bar",
                    ),
                    Glyph::Bookmark,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pin_current_inspector_tab_action(cx);
                })),
            )
            .when(!is_detached, |row| {
                row.child(
                    icon_button(
                        "detach-side-pane-window",
                        self.tr(
                            "撕离为独立检视窗口",
                            "Tear off Side Pane to separate window",
                        ),
                        Glyph::ExternalLink,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.detach_side_pane_to_window(cx);
                    })),
                )
                .child(
                    icon_button("close-review", self.tr("关闭", "Close"), Glyph::X).on_click(
                        cx.listener(|this, _, window, cx| this.toggle_review(window, cx)),
                    ),
                )
            })
            .when_some(
                window.filter(|_| show_docked_caption_controls),
                |row, win| row.child(self.window_caption_controls(win, colors)),
            );

        let changed_files_count = self.review.files.len();
        let diff_tab_label: SharedString = if changed_files_count > 0 {
            format!("{} ({changed_files_count})", self.tr("变更", "Changes")).into()
        } else {
            self.tr("变更", "Changes").into()
        };

        let tabs_bar = div()
            .h_flex()
            .items_center()
            .justify_between()
            .gap(px(4.))
            .px_3()
            .py(px(6.))
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .child(
                div().h_flex().items_center().gap(px(4.)).children(
                    [
                        (RightPanelTab::Summary, self.tr("摘要", "Summary").into()),
                        (RightPanelTab::Diff, diff_tab_label),
                        (RightPanelTab::Files, self.tr("文件", "Files").into()),
                        (RightPanelTab::Preview, self.tr("预览", "Preview").into()),
                    ]
                    .into_iter()
                    .map(|(tab, label): (RightPanelTab, SharedString)| {
                        Button::new(format!("rp-tab-{tab:?}"))
                            .ghost()
                            .xsmall()
                            .h(px(26.))
                            .px(px(9.))
                            .rounded(px(6.))
                            .selected(self.overlay_ui.right_panel_tab == tab)
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.overlay_ui.right_panel_tab = tab;
                                this.overlay_ui.active_pinned_tab_id = None;
                                this.notify_review(cx);
                            }))
                    }),
                ),
            )
            .child(self.review_secondary_tabs_menu(colors, cx));

        let pinned_strip = (!self.overlay_ui.pinned_inspector_tabs.is_empty())
            .then(|| self.render_pinned_inspector_strip(colors, cx));

        if !is_diff_tab {
            let panel_body = match self.overlay_ui.right_panel_tab {
                RightPanelTab::Summary => self.summary_panel_body(cx),
                RightPanelTab::Files => self.files_browser_panel(colors, cx),
                RightPanelTab::Search => self.workspace_search_panel(colors, cx),
                RightPanelTab::Preview => self.dev_server_preview_panel(colors, cx),
                RightPanelTab::GitHub => self.github_panel(colors, cx),
                RightPanelTab::Worktrees => self.worktrees_panel(colors, cx),
                RightPanelTab::Checkpoints => self.checkpoints_panel(colors, cx),
                RightPanelTab::Problems => self.problems_panel(colors, cx),
                RightPanelTab::Diff => unreachable!(),
            };
            let side_focus = self.review_ui.side_pane_focus.clone();
            return div()
                .id("side-pane-island-surface-alt")
                .v_flex()
                .flex_1()
                .min_h_0()
                .h_full()
                .min_w_0()
                .bg(rgb(colors.root_bg))
                .track_focus(&side_focus)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.overlay_ui.focused_island_index != 2 {
                            this.overlay_ui.focused_island_index = 2;
                            cx.notify();
                        }
                    }),
                )
                .child(header)
                .child(tabs_bar)
                .when_some(pinned_strip, |col, strip| col.child(strip))
                .child(panel_body)
                .into_any_element();
        }

        let local_sec_findings = if let Some(ref sel) = self.review.selected {
            if !self.review.diff.trim().is_empty() {
                review::audit_diff_security_impact(&[(sel.clone(), self.review.diff.clone())])
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let content = self.review_diff_content(&files, state, colors, cx);
        let git_footer = self.review_git_footer(colors, cx);
        let side_focus = self.review_ui.side_pane_focus.clone();
        div()
            .id("side-pane-island-surface-diff")
            .v_flex()
            .flex_1()
            .min_h_0()
            .h_full()
            .min_w_0()
            .bg(rgb(colors.root_bg))
            .track_focus(&side_focus)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.overlay_ui.focused_island_index != 2 {
                        this.overlay_ui.focused_island_index = 2;
                        cx.notify();
                    }
                }),
            )
            .child(header)
            .child(tabs_bar)
            .when_some(pinned_strip, |col, strip| col.child(strip))
            .when(!local_sec_findings.is_empty(), |col| {
                let first = &local_sec_findings[0];
                let cnt = local_sec_findings.len();
                let findings_for_ai = local_sec_findings.clone();
                col.child(
                    div()
                        .id("local-diff-security-banner")
                        .mx_3()
                        .mt_2()
                        .px_3()
                        .py_1p5()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgba(colors.destructive_surface))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .h_flex()
                                .items_center()
                                .gap(px(5.))
                                .min_w_0()
                                .text_size(px(11.5))
                                .text_color(rgb(colors.workflow_error))
                                .child(crate::brand_icons::vector_micro_icon(
                                    crate::brand_icons::VectorMicroGlyph::Shield,
                                    12.,
                                    colors.workflow_error,
                                ))
                                .child(
                                    div().min_w_0().truncate().child(
                                        if self.language == Language::Chinese {
                                            format!(
                                                "安全提示 ({cnt})：`{}`:L{} — {}",
                                                first.file, first.line, first.title_zh
                                            )
                                        } else {
                                            format!(
                                                "Security ({cnt}): `{}`:L{} — {}",
                                                first.file, first.line, first.title_en
                                            )
                                        },
                                    ),
                                ),
                        )
                        .child(
                            Button::new("local-diff-sec-fix-ai")
                                .secondary()
                                .xsmall()
                                .child(self.tr("AI 修复隐患", "Fix with AI"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let bullets: Vec<String> = findings_for_ai
                                        .iter()
                                        .take(12)
                                        .map(|f| {
                                            format!(
                                                "- [{} {}] `{}`:L{} — {}",
                                                f.severity.label_en(),
                                                f.rule_id,
                                                f.file,
                                                f.line,
                                                f.title_en
                                            )
                                        })
                                        .collect();
                                    let prompt = format!(
                                        "Audit and remediate these security findings in the active workspace diff:\n{}",
                                        bullets.join("\n")
                                    );
                                    this.prefill_composer_draft(prompt, window, cx);
                                })),
                        ),
                )
            })
            .child(content)
            .child(div().px_3().pb_3().child(git_footer))
            .into_any_element()
    }

    /// ZCode `32px` Ghost Tab Strip for multi-instance pinned inspection surfaces.
    fn render_pinned_inspector_strip(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dark = Theme::global(cx).is_dark();
        let active_id = self.overlay_ui.active_pinned_tab_id.as_deref();
        let popout_tip = self.tr("弹出为独立伴随窗口", "Pop out into companion window");
        div()
            .id("side-pane-pinned-ghost-strip")
            .h(px(32.))
            .px_3()
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.root_bg))
            .h_flex()
            .items_center()
            .gap(px(4.))
            .overflow_x_hidden()
            .children(self.overlay_ui.pinned_inspector_tabs.iter().map(|tab| {
                let tid = tab.id.clone();
                let pop_tid = tab.id.clone();
                let close_tid = tab.id.clone();
                let selected = active_id == Some(tab.id.as_str());
                let grp: SharedString = format!("pinned-tab-grp-{}", tab.id).into();
                let grp_pop = grp.clone();
                let grp_close = grp.clone();
                let leading_icon: AnyElement = match &tab.target {
                    PinnedInspectorTarget::File { rel_path, .. } => {
                        crate::brand_icons::file_type_icon(rel_path, 12., dark).into_any_element()
                    }
                    PinnedInspectorTarget::DiffFile {
                        rel_path: Some(rel_path),
                        ..
                    } => crate::brand_icons::file_type_icon(rel_path, 12., dark).into_any_element(),
                    PinnedInspectorTarget::DiffFile { rel_path: None, .. } => {
                        Icon::new(Glyph::GitCompareArrows)
                            .size(px(11.5))
                            .into_any_element()
                    }
                    PinnedInspectorTarget::Trajectory { .. } => {
                        Icon::new(Glyph::Workflow).size(px(11.5)).into_any_element()
                    }
                    PinnedInspectorTarget::Problems => Icon::new(Glyph::CircleAlert)
                        .size(px(11.5))
                        .into_any_element(),
                    PinnedInspectorTarget::Artifact { .. } => {
                        Icon::new(Glyph::FileText).size(px(11.5)).into_any_element()
                    }
                };

                div()
                    .id(SharedString::from(format!("pinned-insp-tab-{}", tab.id)))
                    .group(grp)
                    .max_w(px(164.))
                    .h(px(24.))
                    .px(px(7.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .h_flex()
                    .items_center()
                    .gap(px(4.))
                    .bg(if selected {
                        rgba(colors.selected)
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(|s| {
                        if selected {
                            s.bg(rgba(colors.selected))
                        } else {
                            s.bg(rgba(colors.hover))
                        }
                    })
                    .text_size(px(11.5))
                    .text_color(if selected {
                        rgb(colors.text_primary)
                    } else {
                        rgba(colors.foreground_subtle)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.activate_pinned_inspector_tab(&tid, cx);
                    }))
                    .child(leading_icon)
                    .child(div().flex_1().min_w_0().truncate().child(tab.label.clone()))
                    .child(
                        div()
                            .id(SharedString::from(format!("pinned-insp-pop-{}", tab.id)))
                            .size(px(15.))
                            .rounded(px(4.))
                            .flex_shrink_0()
                            .h_flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.0)
                            .group_hover(grp_pop, |s| s.opacity(0.95))
                            .hover(|s| s.bg(rgba(colors.hover)))
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(popout_tip)
                                    .build(window, cx)
                            })
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.popout_pinned_inspector_tab(&pop_tid, cx);
                            }))
                            .child(Icon::new(Glyph::ArrowUpRight).size(px(10.))),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("pinned-insp-close-{}", tab.id)))
                            .size(px(15.))
                            .rounded(px(4.))
                            .flex_shrink_0()
                            .h_flex()
                            .items_center()
                            .justify_center()
                            .opacity(if selected { 0.8 } else { 0.0 })
                            .group_hover(grp_close, |s| s.opacity(1.0))
                            .hover(|s| s.bg(rgba(colors.hover)))
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_pinned_inspector_tab(&close_tid, cx);
                            }))
                            .child(Icon::new(Glyph::X).size(px(10.))),
                    )
            }))
            .into_any_element()
    }

    pub fn pin_current_inspector_tab_action(&mut self, cx: &mut Context<Self>) {
        let is_zh = self.language == Language::Chinese;
        let (label, target) = match self.overlay_ui.right_panel_tab {
            RightPanelTab::Files => {
                if let Some(rel) = self.ws_ops.selected_preview_file.clone() {
                    let line = self.ws_ops.preview_line_start;
                    let base = rel.rsplit(['/', '\\']).next().unwrap_or(&rel);
                    let lbl = match line {
                        Some(ln) => format!("{base}:{ln}"),
                        None => base.to_string(),
                    };
                    (
                        lbl,
                        PinnedInspectorTarget::File {
                            rel_path: rel,
                            line,
                        },
                    )
                } else {
                    return;
                }
            }
            RightPanelTab::Diff => {
                let sel = self.review.selected.clone();
                let mode = self.review.mode;
                let lbl = if let Some(ref rel) = sel {
                    let base = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
                    format!("Δ {base}")
                } else if is_zh {
                    "Δ 全部变更".to_string()
                } else {
                    "Δ All Changes".to_string()
                };
                (
                    lbl,
                    PinnedInspectorTarget::DiffFile {
                        rel_path: sel,
                        mode,
                    },
                )
            }
            RightPanelTab::Problems => (
                if is_zh {
                    "诊断问题".to_string()
                } else {
                    "Problems".to_string()
                },
                PinnedInspectorTarget::Problems,
            ),
            RightPanelTab::Summary => {
                if self.overlay_ui.summary_section_filter == 5 {
                    let rf = self.overlay_ui.trajectory_role_filter;
                    let lbl = if is_zh {
                        "模型轨迹".to_string()
                    } else {
                        "Trajectory".to_string()
                    };
                    (lbl, PinnedInspectorTarget::Trajectory { role_filter: rf })
                } else if let Some(art) = self.artifact_pane.clone() {
                    (
                        art.title.clone(),
                        PinnedInspectorTarget::Artifact {
                            id: art.id,
                            title: art.title,
                            kind: art.kind,
                            content: art.content,
                        },
                    )
                } else {
                    let rf = self.overlay_ui.trajectory_role_filter;
                    let lbl = if is_zh {
                        "模型轨迹".to_string()
                    } else {
                        "Trajectory".to_string()
                    };
                    (lbl, PinnedInspectorTarget::Trajectory { role_filter: rf })
                }
            }
            _ => {
                let rf = self.overlay_ui.trajectory_role_filter;
                (
                    if is_zh {
                        "模型轨迹".to_string()
                    } else {
                        "Trajectory".to_string()
                    },
                    PinnedInspectorTarget::Trajectory { role_filter: rf },
                )
            }
        };

        if let Some(existing) = self
            .overlay_ui
            .pinned_inspector_tabs
            .iter()
            .find(|t| t.target == target)
        {
            self.overlay_ui.active_pinned_tab_id = Some(existing.id.clone());
            self.notify_review(cx);
            return;
        }

        let next_idx = self.overlay_ui.pinned_inspector_tabs.len() + 1;
        let id = format!(
            "pin-{}-{}",
            next_idx,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() % 100_000)
                .unwrap_or(0)
        );
        self.overlay_ui
            .pinned_inspector_tabs
            .push(PinnedInspectorTab {
                id: id.clone(),
                label,
                target,
            });
        self.overlay_ui.active_pinned_tab_id = Some(id);
        self.schedule_save(cx);
        self.notify_review(cx);
    }

    pub fn activate_pinned_inspector_tab(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        let Some(tab) = self
            .overlay_ui
            .pinned_inspector_tabs
            .iter()
            .find(|t| t.id == tab_id)
            .cloned()
        else {
            return;
        };
        self.overlay_ui.active_pinned_tab_id = Some(tab.id);
        self.review_ui.review_visible = true;
        match tab.target {
            PinnedInspectorTarget::File { rel_path, line } => {
                self.overlay_ui.right_panel_tab = RightPanelTab::Files;
                self.open_file_preview_with_line(rel_path, line, cx);
            }
            PinnedInspectorTarget::DiffFile { rel_path, mode } => {
                self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
                self.review.mode = mode;
                self.review.selected = rel_path;
                self.refresh_review(cx);
            }
            PinnedInspectorTarget::Trajectory { role_filter } => {
                self.workflow_pane = None;
                self.overlay_ui.right_panel_tab = RightPanelTab::Summary;
                self.overlay_ui.summary_section_filter = 5;
                self.overlay_ui.trajectory_role_filter = role_filter;
            }
            PinnedInspectorTarget::Problems => {
                self.overlay_ui.right_panel_tab = RightPanelTab::Problems;
            }
            PinnedInspectorTarget::Artifact {
                id,
                title,
                kind,
                content,
            } => {
                self.artifact_pane = Some(crate::ArtifactPaneState {
                    id,
                    title,
                    kind,
                    content,
                });
                self.artifact_visible = true;
                self.workflow_pane = None;
                self.overlay_ui.right_panel_tab = RightPanelTab::Summary;
                self.overlay_ui.summary_section_filter = 3;
            }
        }
        self.schedule_save(cx);
        self.notify_review(cx);
        cx.notify();
    }

    pub fn close_pinned_inspector_tab(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        self.overlay_ui
            .pinned_inspector_tabs
            .retain(|t| t.id != tab_id);
        if self.overlay_ui.active_pinned_tab_id.as_deref() == Some(tab_id) {
            self.overlay_ui.active_pinned_tab_id = self
                .overlay_ui
                .pinned_inspector_tabs
                .last()
                .map(|t| t.id.clone());
        }
        self.schedule_save(cx);
        self.notify_review(cx);
    }

    pub fn popout_pinned_inspector_tab(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        let Some(tab) = self
            .overlay_ui
            .pinned_inspector_tabs
            .iter()
            .find(|t| t.id == tab_id)
            .cloned()
        else {
            return;
        };
        let ws = self.active_workspace_dir();
        let lang = self.language;
        match tab.target {
            PinnedInspectorTarget::File { rel_path, line } => {
                crate::popout_window::open_popout_file_preview(ws, rel_path, line, lang, cx);
            }
            PinnedInspectorTarget::DiffFile { .. } => {
                crate::popout_window::open_popout_diff(ws, lang, cx);
            }
            PinnedInspectorTarget::Trajectory { role_filter } => {
                let weak = cx.entity().downgrade();
                let sid = self.session.id.clone();
                crate::popout_window::open_popout_trajectory_live(weak, sid, role_filter, lang, cx);
            }
            PinnedInspectorTarget::Problems | PinnedInspectorTarget::Artifact { .. } => {
                self.activate_pinned_inspector_tab(tab_id, cx);
                self.detach_side_pane_to_window(cx);
            }
        }
    }

    pub fn detach_side_pane_to_window(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.side_pane_detached {
            return;
        }
        self.review_ui.review_visible = true;
        self.review_ui.side_pane_detached = true;
        if self.overlay_ui.focused_island_index == 2 {
            self.overlay_ui.focused_island_index = 0;
        }
        let app_ent = cx.entity();
        let lang = self.language;
        crate::popout_window::open_detached_dock_window(
            app_ent,
            crate::popout_window::DetachedDockKind::SidePane,
            lang,
            cx,
        );
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn dock_back_side_pane(&mut self, cx: &mut Context<Self>) {
        self.review_ui.side_pane_detached = false;
        self.review_ui.review_visible = true;
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn toggle_detach_side_pane_action(&mut self, cx: &mut Context<Self>) {
        if self.review_ui.side_pane_detached {
            self.dock_back_side_pane(cx);
        } else {
            self.detach_side_pane_to_window(cx);
        }
    }

    pub fn detach_terminal_to_window(&mut self, cx: &mut Context<Self>) {
        if self.terminal_ui.terminal_detached {
            return;
        }
        self.terminal_ui.terminal_visible = true;
        if !self.pty_manager.show_agent_logs {
            let cwd = self.active_workspace_dir();
            let _ = self.pty_manager.ensure_tab(&cwd);
            self.sync_terminal_workspaces(cx);
            self.start_pty_poller(cx);
        }
        self.terminal_ui.terminal_detached = true;
        if self.overlay_ui.focused_island_index == 1 {
            self.overlay_ui.focused_island_index = 0;
        }
        let app_ent = cx.entity();
        let lang = self.language;
        crate::popout_window::open_detached_dock_window(
            app_ent,
            crate::popout_window::DetachedDockKind::Terminal,
            lang,
            cx,
        );
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn dock_back_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminal_ui.terminal_detached = false;
        self.terminal_ui.terminal_visible = true;
        self.start_pty_poller(cx);
        self.schedule_save(cx);
        cx.notify();
    }

    pub fn toggle_detach_terminal_action(&mut self, cx: &mut Context<Self>) {
        if self.terminal_ui.terminal_detached {
            self.dock_back_terminal(cx);
        } else {
            self.detach_terminal_to_window(cx);
        }
    }

    /// Cycles keyboard focus across the 3 docked workbench islands:
    /// `0` = `ConversationIsland`, `1` = `TerminalIsland`, `2` = `SidePaneIsland`.
    /// If only `ConversationIsland` is docked open, pressing the shortcut opens & focuses
    /// `TerminalIsland` (`delta > 0`) or `SidePaneIsland` (`delta < 0`) so navigation is immediate.
    pub fn cycle_workspace_island_focus(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.show_settings {
            self.settings_ui.show_settings = false;
        }
        let vp_w = window.viewport_size().width;
        let mut available: Vec<u8> = vec![0];
        if self.is_terminal_docked_open() {
            available.push(1);
        }
        if self.is_side_pane_docked_open(vp_w) || self.is_side_pane_narrow_docked_open(vp_w) {
            available.push(2);
        }
        let target_island = if available.len() <= 1 {
            if delta >= 0 && !self.terminal_ui.terminal_detached {
                self.terminal_ui.terminal_visible = true;
                if !self.pty_manager.show_agent_logs {
                    let cwd = self.active_workspace_dir();
                    let _ = self.pty_manager.ensure_tab(&cwd);
                    self.sync_terminal_workspaces(cx);
                    self.start_pty_poller(cx);
                }
                1
            } else if !self.review_ui.side_pane_detached {
                self.review_ui.review_visible = true;
                self.refresh_review(cx);
                2
            } else {
                0
            }
        } else {
            // Detect currently focused island from live GPUI focus handles, falling back to state
            let live_island = if self.terminal_ui.terminal_workspaces.iter().any(|ws| {
                let mut panes = Vec::new();
                ws.root.collect_panes(&mut panes);
                panes
                    .into_iter()
                    .any(|p| p.focus.as_ref().is_some_and(|fh| fh.is_focused(window)))
            }) {
                1
            } else if self.review_ui.side_pane_focus.is_focused(window)
                || self
                    .review_ui
                    .review_search
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            {
                2
            } else if self
                .input_state
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            {
                0
            } else {
                self.overlay_ui.focused_island_index
            };
            let pos = available
                .iter()
                .position(|&idx| idx == live_island)
                .unwrap_or(0) as isize;
            let len = available.len() as isize;
            let next_pos = ((pos + delta).rem_euclid(len)) as usize;
            available[next_pos]
        };

        self.overlay_ui.focused_island_index = target_island;
        match target_island {
            0 => {
                self.input_state.update(cx, |inp, cx| inp.focus(window, cx));
            }
            1 => {
                self.sync_terminal_workspaces(cx);
                if let Some(active_gid) = self.terminal_ui.active_workspace_group_id.clone() {
                    if let Some(ws) = self
                        .terminal_ui
                        .terminal_workspaces
                        .iter()
                        .find(|w| w.group_id == active_gid)
                    {
                        let pid = ws.focused_pane().pane_id.clone();
                        self.focus_terminal_pane_action(&active_gid, &pid, Some(window), cx);
                    }
                } else {
                    self.terminal_ui.terminal_pty_focus.focus(window, cx);
                }
            }
            2 => {
                if self.overlay_ui.right_panel_tab == RightPanelTab::Diff {
                    self.review_ui
                        .review_search
                        .update(cx, |inp, cx| inp.focus(window, cx));
                } else {
                    self.review_ui.side_pane_focus.focus(window, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn write_workbench_layout_into_preferences(
        &self,
        prefs: &mut cnx_app::desktop_state::Preferences,
    ) {
        use cnx_app::desktop_state::PersistedWorkspaceWorkbenchLayout;
        let ws_key = self.active_workspace_dir().display().to_string();
        if ws_key.trim().is_empty() {
            return;
        }
        let active_terminal_workspace_index = self
            .terminal_ui
            .active_workspace_group_id
            .as_deref()
            .and_then(|gid| {
                self.terminal_ui
                    .terminal_workspaces
                    .iter()
                    .position(|w| w.group_id == gid)
            })
            .unwrap_or(0);
        let pty_tabs = &self.pty_manager.tabs;
        let lookup_cwd = |pty_tab_id: &str| -> Option<String> {
            pty_tabs
                .iter()
                .find(|t| t.id == pty_tab_id)
                .map(|t| t.display_cwd().display().to_string())
        };
        let terminal_workspaces = self
            .terminal_ui
            .terminal_workspaces
            .iter()
            .take(12)
            .map(|ws| ws.to_persisted(&lookup_cwd))
            .collect();
        let pinned_inspector_tabs = self
            .overlay_ui
            .pinned_inspector_tabs
            .iter()
            .take(20)
            .map(PinnedInspectorTab::to_persisted)
            .collect();

        let snapshot = PersistedWorkspaceWorkbenchLayout {
            review_visible: self.review_ui.review_visible,
            side_pane_detached: self.review_ui.side_pane_detached,
            right_panel_tab_key: crate::ui_state::right_panel_tab_to_key(
                self.overlay_ui.right_panel_tab,
            )
            .to_string(),
            terminal_visible: self.terminal_ui.terminal_visible,
            terminal_detached: self.terminal_ui.terminal_detached,
            terminal_tools_drawer_open: self.terminal_ui.terminal_tools_drawer_open,
            active_terminal_workspace_index,
            terminal_workspaces,
            pinned_inspector_tabs,
            active_pinned_tab_id: self.overlay_ui.active_pinned_tab_id.clone(),
        };
        if prefs.workspace_workbench_layouts.len() >= 32
            && !prefs.workspace_workbench_layouts.contains_key(&ws_key)
        {
            if let Some(victim) = prefs.workspace_workbench_layouts.keys().next().cloned() {
                prefs.workspace_workbench_layouts.remove(&victim);
            }
        }
        prefs.workspace_workbench_layouts.insert(ws_key, snapshot);
    }

    pub(crate) fn snapshot_active_workspace_workbench_layout(&mut self) {
        let mut next_map = std::mem::take(&mut self.preferences.workspace_workbench_layouts);
        let mut scratch = cnx_app::desktop_state::Preferences {
            workspace_workbench_layouts: std::mem::take(&mut next_map),
            ..cnx_app::desktop_state::Preferences::default()
        };
        self.write_workbench_layout_into_preferences(&mut scratch);
        self.preferences.workspace_workbench_layouts = scratch.workspace_workbench_layouts;
    }

    pub(crate) fn restore_active_workspace_workbench_layout(
        &mut self,
        spawn_detached_windows: bool,
        cx: &mut Context<Self>,
    ) {
        let ws_dir = self.active_workspace_dir();
        let ws_key = ws_dir.display().to_string();
        let Some(saved) = self
            .preferences
            .workspace_workbench_layouts
            .get(&ws_key)
            .cloned()
        else {
            return;
        };

        self.overlay_ui.pinned_inspector_tabs = saved
            .pinned_inspector_tabs
            .iter()
            .map(PinnedInspectorTab::from_persisted)
            .collect();
        self.overlay_ui.active_pinned_tab_id = saved.active_pinned_tab_id.filter(|aid| {
            self.overlay_ui
                .pinned_inspector_tabs
                .iter()
                .any(|t| &t.id == aid)
        });
        if !saved.right_panel_tab_key.is_empty() {
            self.overlay_ui.right_panel_tab =
                crate::ui_state::right_panel_tab_from_key(&saved.right_panel_tab_key);
        }
        self.review_ui.review_visible = saved.review_visible || saved.side_pane_detached;
        self.terminal_ui.terminal_visible = saved.terminal_visible || saved.terminal_detached;
        self.terminal_ui.terminal_tools_drawer_open = saved.terminal_tools_drawer_open;

        // Reconstruct persisted binary split terminal workspaces when terminal is active in GUI mode
        if spawn_detached_windows
            && self.terminal_ui.terminal_visible
            && !self.pty_manager.show_agent_logs
            && self.terminal_ui.terminal_workspaces.is_empty()
        {
            let fallback_ws = ws_dir.clone();
            let mut next_seq = self.terminal_ui.next_terminal_seq;
            let mut restored_workspaces = Vec::new();
            for (ws_idx, saved_ws) in saved.terminal_workspaces.iter().enumerate() {
                let root_opt = crate::terminal_split::TerminalSplitNode::from_persisted(
                    &saved_ws.root,
                    0,
                    &mut next_seq,
                    &mut |cwd_opt, pane_seq| {
                        let target_dir = cwd_opt
                            .map(std::path::PathBuf::from)
                            .filter(|p| p.is_dir())
                            .unwrap_or_else(|| fallback_ws.clone());
                        let opened = self.pty_manager.open_tab(&target_dir).ok()?;
                        let tab_id = opened.id.clone();
                        let focus = cx.focus_handle();
                        Some(crate::terminal_split::TerminalPaneRuntime::new(
                            format!("term-pane-{pane_seq}"),
                            tab_id,
                            focus,
                        ))
                    },
                );
                if let Some(root) = root_opt {
                    let mut leaf_panes = Vec::new();
                    root.collect_panes(&mut leaf_panes);
                    let focus_idx = saved_ws
                        .focused_leaf_index
                        .min(leaf_panes.len().saturating_sub(1));
                    let focused_pane_id = leaf_panes
                        .get(focus_idx)
                        .map(|p| p.pane_id.clone())
                        .unwrap_or_else(|| root.first_pane().pane_id.clone());
                    let group_id = format!("term-ws-restored-{ws_idx}-{next_seq}");
                    next_seq = next_seq.saturating_add(1);
                    restored_workspaces.push(crate::terminal_split::TerminalWorkspaceTab {
                        group_id,
                        root,
                        focused_pane_id,
                    });
                }
            }
            self.terminal_ui.next_terminal_seq = next_seq;
            if !restored_workspaces.is_empty() {
                let active_idx = saved
                    .active_terminal_workspace_index
                    .min(restored_workspaces.len() - 1);
                let active_gid = restored_workspaces[active_idx].group_id.clone();
                let active_pty_id = restored_workspaces[active_idx]
                    .focused_pane()
                    .pty_tab_id
                    .clone();
                self.terminal_ui.terminal_workspaces = restored_workspaces;
                self.terminal_ui.active_workspace_group_id = Some(active_gid);
                self.pty_manager.active_tab_id = Some(active_pty_id);
                self.start_pty_poller(cx);
            } else if self.pty_manager.ensure_tab(&ws_dir).is_ok() {
                self.sync_terminal_workspaces(cx);
                self.start_pty_poller(cx);
            }
        }

        if self.review_ui.review_visible {
            self.refresh_review(cx);
        }
        if let Some(active_pin) = self.overlay_ui.active_pinned_tab_id.clone() {
            self.activate_pinned_inspector_tab(&active_pin, cx);
        }

        if spawn_detached_windows {
            if saved.side_pane_detached {
                self.review_ui.side_pane_detached = false;
                self.detach_side_pane_to_window(cx);
            }
            if saved.terminal_detached {
                self.terminal_ui.terminal_detached = false;
                self.detach_terminal_to_window(cx);
            }
        } else {
            self.review_ui.side_pane_detached = saved.side_pane_detached;
            self.terminal_ui.terminal_detached = saved.terminal_detached;
        }
    }

    pub(crate) fn handle_detach_slash_command(
        &mut self,
        target: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let norm = target.unwrap_or("side").trim().to_ascii_lowercase();
        let ws = self.active_workspace_dir();
        let lang = self.language;
        match norm.as_str() {
            "" | "side" | "review" | "inspector" => {
                if self.review_ui.side_pane_detached {
                    self.dock_back_side_pane(cx);
                } else {
                    self.detach_side_pane_to_window(cx);
                }
            }
            "terminal" | "term" | "pty" => {
                if self.terminal_ui.terminal_detached {
                    self.dock_back_terminal(cx);
                } else {
                    self.detach_terminal_to_window(cx);
                }
            }
            "trajectory" | "trace" => {
                let weak = cx.entity().downgrade();
                let sid = self.session.id.clone();
                let rf = self.overlay_ui.trajectory_role_filter;
                crate::popout_window::open_popout_trajectory_live(weak, sid, rf, lang, cx);
            }
            "diff" => {
                crate::popout_window::open_popout_diff(ws, lang, cx);
            }
            "thread" | "chat" => {
                let weak = cx.entity().downgrade();
                let sid = self.session.id.clone();
                let title = self.session.title.clone();
                let msgs = self.session.messages.clone();
                let running = self.is_executing;
                crate::popout_window::open_popout_thread_live(
                    weak, sid, title, msgs, running, lang, cx,
                );
            }
            "dock" | "back" | "all" => {
                if self.review_ui.side_pane_detached {
                    self.dock_back_side_pane(cx);
                }
                if self.terminal_ui.terminal_detached {
                    self.dock_back_terminal(cx);
                }
            }
            _ => {
                self.detach_side_pane_to_window(cx);
            }
        }
    }
}
