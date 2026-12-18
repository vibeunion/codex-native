use super::*;
use crate::ui_state::{PinnedInspectorTab, PinnedInspectorTarget};

impl PiDesktopApp {
    pub(super) fn render_pinned_inspector_strip(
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
                    PinnedInspectorTarget::Logs => {
                        Icon::new(Glyph::FileText).size(px(11.5)).into_any_element()
                    }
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
            RightPanelTab::Logs => (
                if is_zh {
                    "诊断日志".to_string()
                } else {
                    "Logs".to_string()
                },
                PinnedInspectorTarget::Logs,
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
            PinnedInspectorTarget::Logs => {
                self.overlay_ui.right_panel_tab = RightPanelTab::Logs;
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
            PinnedInspectorTarget::Problems
            | PinnedInspectorTarget::Logs
            | PinnedInspectorTarget::Artifact { .. } => {
                self.activate_pinned_inspector_tab(tab_id, cx);
                self.detach_side_pane_to_window(cx);
            }
        }
    }
}
