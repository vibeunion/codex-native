use super::*;

impl PiDesktopApp {
    #[inline]
    pub(crate) fn is_side_pane_logically_open(&self) -> bool {
        (self.review_ui.review_visible
            || self.workflow_pane_active()
            || (self.artifact_visible && self.artifact_pane.is_some()))
            && !self.settings_ui.show_settings
    }

    #[inline]
    pub(crate) fn is_side_pane_docked_open(&self, viewport_width: Pixels) -> bool {
        self.is_side_pane_logically_open()
            && !self.review_ui.side_pane_detached
            && !crate::ui_primitives::review_uses_single_column(viewport_width)
    }

    #[inline]
    pub(crate) fn is_side_pane_narrow_docked_open(&self, viewport_width: Pixels) -> bool {
        self.is_side_pane_logically_open()
            && !self.review_ui.side_pane_detached
            && crate::ui_primitives::review_uses_single_column(viewport_width)
    }

    #[inline]
    pub(crate) fn is_terminal_docked_open(&self) -> bool {
        self.terminal_ui.terminal_visible
            && !self.terminal_ui.terminal_detached
            && !self.settings_ui.show_settings
    }

    /// Title of the page currently shown in the workbench (settings page, a nav page, or the
    /// active thread title). Used by both the in-app header and the OS window title.
    pub(crate) fn current_page_title(&self) -> String {
        if self.settings_ui.show_settings {
            self.t().settings.to_string()
        } else {
            match self.sidebar.selected_nav {
                "code_review" => self.tr("PR / MR 评审", "PR / MR").to_string(),
                "skills" => self.t().skills_tools.to_string(),
                "automations" => self.t().automations.to_string(),
                "history" => self.t().conversation_history.to_string(),
                "activity" => self.tr("活动中心", "Activity").to_string(),
                _ => {
                    let clean = cnx_protocol::clean_session_title_text(&self.session.title, 56);
                    if clean.is_empty() {
                        self.session.title.clone()
                    } else {
                        clean
                    }
                }
            }
        }
    }

    /// Mirror the current thread/page into the OS window title so taskbar hover,
    /// Alt+Tab and window managers can tell threads and windows apart.
    pub(crate) fn sync_os_window_title(&mut self, window: &mut gpui::Window) {
        let brand = self.identity.brand_name.trim();
        let page = self.current_page_title();
        let target = if page.trim().is_empty() || page.trim() == brand {
            brand.to_string()
        } else {
            format!("{} - {brand}", page.trim())
        };
        if *self.caches.last_os_window_title.borrow() == target {
            return;
        }
        window.set_window_title(&target);
        *self.caches.last_os_window_title.borrow_mut() = target;
    }

    /// Keeps the workbench root as the live focus target on pages that do not render the
    /// composer (settings, automations, skills, history, activity, PR review). When the focused
    /// composer input unmounts, GPUI keeps pointing at the stale focus handle and falls back to
    /// the window root for action dispatch, which drops the `Desktop` key context — every
    /// `Ctrl+...` shortcut (including Ctrl+N for a new task) silently stops firing. Moving focus
    /// back to the tracked workbench root restores the key context for those pages.
    pub(crate) fn keep_workbench_shortcuts_focused(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let composer_page = !self.settings_ui.show_settings && self.sidebar.selected_nav == "chat";
        let page_key = format!(
            "{}:{}",
            self.settings_ui.show_settings, self.sidebar.selected_nav
        );
        let page_changed = {
            let mut last = self.caches.last_page_key.borrow_mut();
            if *last == page_key {
                false
            } else {
                *last = page_key;
                true
            }
        };
        if page_changed && !composer_page {
            self.scroll_ui.root_focus.focus(window, cx);
        }
    }

    pub(crate) fn window_caption_controls(
        &self,
        window: &gpui::Window,
        c: &ThemeColors,
    ) -> AnyElement {
        let is_windows = cfg!(target_os = "windows");
        let is_linux_csd = cfg!(target_os = "linux")
            && matches!(
                window.window_decorations(),
                gpui::Decorations::Client { .. }
            );
        if !is_windows && !is_linux_csd {
            return div().into_any_element();
        }
        let max_icon = if window.is_maximized() {
            Glyph::WindowRestore
        } else {
            Glyph::WindowMaximize
        };
        let max_tip = if window.is_maximized() {
            self.tr("向下还原", "Restore")
        } else {
            self.tr("最大化", "Maximize")
        };
        let min_tip = self.tr("最小化", "Minimize");
        let close_tip = self.tr("关闭", "Close");

        div()
            .id("window-caption-controls")
            .h_full()
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .border_l_1()
            .border_color(rgba(c.card_border))
            .ml_1()
            .child(
                div()
                    .id("win-ctrl-minimize")
                    .w(px(44.))
                    .h_full()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgba(c.foreground_subtle))
                    .hover(|s| s.bg(rgba(c.hover)).text_color(rgb(c.text_primary)))
                    .active(|s| s.bg(rgba(c.selected)).text_color(rgb(c.text_primary)))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(min_tip).build(window, cx)
                    })
                    .when(is_windows, |el| {
                        el.window_control_area(gpui::WindowControlArea::Min)
                    })
                    .when(is_linux_csd, |el| {
                        el.on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(|_, window, cx| {
                            cx.stop_propagation();
                            window.minimize_window();
                        })
                    })
                    .child(Icon::new(Glyph::WindowMinimize).size(px(13.))),
            )
            .child(
                div()
                    .id("win-ctrl-maximize")
                    .w(px(44.))
                    .h_full()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgba(c.foreground_subtle))
                    .hover(|s| s.bg(rgba(c.hover)).text_color(rgb(c.text_primary)))
                    .active(|s| s.bg(rgba(c.selected)).text_color(rgb(c.text_primary)))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(max_tip).build(window, cx)
                    })
                    .when(is_windows, |el| {
                        el.window_control_area(gpui::WindowControlArea::Max)
                    })
                    .when(is_linux_csd, |el| {
                        el.on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(|_, window, cx| {
                            cx.stop_propagation();
                            window.zoom_window();
                        })
                    })
                    .child(Icon::new(max_icon).size(px(13.))),
            )
            .child(
                div()
                    .id("win-ctrl-close")
                    .w(px(46.))
                    .h_full()
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgba(c.foreground_subtle))
                    .hover(|s| s.bg(rgb(0xe81123)).text_color(rgb(0xffffff)))
                    .active(|s| s.bg(rgb(0xc50f1f)).text_color(rgb(0xffffff)))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(close_tip).build(window, cx)
                    })
                    .when(is_windows, |el| {
                        el.window_control_area(gpui::WindowControlArea::Close)
                    })
                    .when(is_linux_csd, |el| {
                        el.on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(|_, window, cx| {
                            cx.stop_propagation();
                            let wh = window.window_handle();
                            crate::diagnostics::record_window_lifecycle_event(
                                "header_titlebar_close",
                                Some(format!("{:?}", wh.window_id())),
                                "CSD titlebar close",
                            );
                            cx.defer(move |app| {
                                let _ = wh.update(app, |_, w, _| w.remove_window());
                            });
                        })
                    })
                    .child(Icon::new(Glyph::WindowClose).size(px(13.))),
            )
            .into_any_element()
    }

    pub(super) fn header(
        &self,
        window: &gpui::Window,
        compact: bool,
        viewport_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self.current_page_title();
        let sidebar_open = self.sidebar.sidebar_visible && !self.settings_ui.show_settings;
        let side_pane_shares_row = self.is_side_pane_docked_open(viewport_width);
        let mut header_width = viewport_width;
        if sidebar_is_visible(sidebar_open, viewport_width) {
            header_width -=
                crate::ui_primitives::effective_sidebar_width_px(self.preferences.sidebar_width_px);
            if !self.settings_ui.show_settings {
                header_width -= px(crate::theme::WORKBENCH_STAGE_INSET_PX + 4.);
            }
        }
        if side_pane_shares_row {
            header_width -= crate::ui_primitives::effective_right_panel_width(
                viewport_width,
                self.preferences.right_panel_width_px,
            ) + px(4.);
        }
        let chrome = header_chrome(header_width, compact);
        let has_messages = !self.session.messages.is_empty();
        let has_custom_caption_controls = !side_pane_shares_row
            && (cfg!(target_os = "windows")
                || (cfg!(target_os = "linux")
                    && matches!(
                        window.window_decorations(),
                        gpui::Decorations::Client { .. }
                    )));

        let has_note = self
            .preferences
            .thread_notes
            .get(&self.session.id)
            .is_some_and(|n| !n.trim().is_empty());
        let any_expanded = self.session.messages.iter().any(|m| {
            m.tool_result
                .as_ref()
                .is_some_and(|tr| self.transcript_ui.expanded_tools.contains(&tr.tool_call_id))
                || m.tool_calls.as_ref().is_some_and(|calls| {
                    calls
                        .iter()
                        .any(|tc| self.transcript_ui.expanded_tools.contains(&tc.id))
                })
        });
        let more_has_active_badge = self.aux_ui.thread_outline_open
            || self.aux_ui.thread_notes_open
            || has_note
            || self.aux_ui.side_chat_open
            || self.aux_ui.split_session_id.is_some()
            || self.aux_ui.tool_errors_only_filter
            || self.transcript_ui.thread_view_filter != ThreadViewFilter::All
            || self.activity.activity_unread > 0
            || !self.aux_ui.export_notice.is_empty();

        div()
            .h(WORKBENCH_HEADER_HEIGHT)
            .w_full()
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .when(has_messages, |row| {
                row.border_b_1().border_color(rgba(c.card_border))
            })
            .child(
                div()
                    .id("workbench-header-row")
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .pl_3()
                    .when(has_custom_caption_controls, |row| row.pr_1())
                    .when(!has_custom_caption_controls, |row| row.pr_3())
                    .when(compact || !self.sidebar.sidebar_visible, |row| {
                        row.pl(px(if cfg!(target_os = "macos") { 96. } else { 14. }))
                    })
                    .when(!compact && !self.sidebar.sidebar_visible, |row| {
                        row.child(
                            icon_button(
                                "show-sidebar",
                                self.tr("展开侧栏", "Show sidebar"),
                                Glyph::PanelLeftOpen,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar.sidebar_visible = true;
                                cx.notify();
                            })),
                        )
                        .child(
                            icon_button(
                                "header-new-task",
                                self.t().new_conversation,
                                Glyph::SquarePen,
                            )
                            .on_click(
                                cx.listener(|this, _, window, cx| this.new_conversation(window, cx)),
                            ),
                        )
                    })
                    .when(compact, |row| {
                        row.children([
                            icon_button("compact-new", self.t().new_conversation, Glyph::SquarePen)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.new_conversation(window, cx)
                                })),
                            icon_button(
                                "compact-history",
                                self.t().conversation_history,
                                Glyph::MessagesSquare,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar.selected_nav = "history";
                                this.settings_ui.show_settings = false;
                                this.overlay_ui.side_pane_full_view = false;
                                cx.notify();
                            })),
                            icon_button("compact-skills", self.t().skills_tools, Glyph::Sparkles)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sidebar.selected_nav = "skills";
                                    this.settings_ui.show_settings = false;
                                    this.overlay_ui.side_pane_full_view = false;
                                    cx.notify();
                                })),
                            icon_button(
                                "compact-auto",
                                self.t().automations,
                                Glyph::CalendarClock,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar.selected_nav = "automations";
                                this.settings_ui.show_settings = false;
                                this.overlay_ui.side_pane_full_view = false;
                                cx.notify();
                            })),
                            icon_button("compact-settings", self.t().settings, Glyph::Settings)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overlay_ui.side_pane_full_view = false;
                                    this.settings_ui.show_settings =
                                        !this.settings_ui.show_settings;
                                    cx.notify();
                                })),
                        ])
                    })
                    .child(
                        header_title_cluster()
                            .when(self.settings_ui.show_settings, |title_row| {
                                title_row.child(crate::ui_primitives::window_drag_spacer())
                            })
                            .when(!self.settings_ui.show_settings, |title_row| {
                            let header_ws = self
                                .session
                                .cwd
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(PathBuf::from)
                                .unwrap_or_else(|| self.active_workspace_dir());
                            let header_ws_full = header_ws.display().to_string();
                            let header_branch = (!projects::is_standalone_workspace(&header_ws)
                                && self.session.worktree_branch.is_none()
                                && self.session.worktree_path.is_none())
                            .then(|| self.session.git_branch.clone())
                            .flatten()
                            .filter(|b| !b.trim().is_empty());

                            let active_sid = self.session.id.clone();
                            let is_header_renaming = self.sidebar.selected_nav == "chat"
                                && self.sidebar.renaming_session_id.as_deref()
                                    == Some(active_sid.as_str());
                            let sb_overridden_to_full = self.preferences.sandbox_mode
                                != cnx_runtime::SandboxMode::FullAccess
                                && self.effective_sandbox_config().mode
                                    == cnx_runtime::SandboxMode::FullAccess;
                            let sb_pill_full_label = chrome.sandbox_pill;

                            title_row
                                .when(is_header_renaming, |row| {
                                    row.child(
                                        div()
                                            .h(WORKBENCH_HEADER_HEIGHT)
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .min_w_0()
                                            .flex_1()
                                            .max_w(px(360.))
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Input::new(&self.sidebar.rename_session_input)
                                                        .h(px(26.)),
                                                ),
                                            )
                                            .child(
                                                icon_button(
                                                    "header-rename-save",
                                                    self.tr("保存标题", "Save title"),
                                                    Glyph::Check,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.commit_rename_conversation(cx);
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    "header-rename-cancel",
                                                    self.tr("取消", "Cancel"),
                                                    Glyph::X,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.sidebar.renaming_session_id = None;
                                                    cx.notify();
                                                })),
                                            ),
                                    )
                                })
                                .when(!is_header_renaming, |row| {
                                    let rename_sid = active_sid.clone();
                                    row.child(
                                        // Only the title cell is draggable; sibling controls need
                                        // client hit tests on Windows.
                                        div()
                                            .h(WORKBENCH_HEADER_HEIGHT)
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .min_w_0()
                                            .flex_1()
                                            .flex_shrink(1.)
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .h_flex()
                                                    .items_center()
                                                    .min_w_0()
                                                    .flex_shrink(1.)
                                                    .overflow_hidden()
                                                    .text_size(self.ui_text(14.))
                                                    .font_semibold()
                                                    .text_color(rgb(c.text_primary))
                                                    .window_control_area(
                                                        gpui::WindowControlArea::Drag,
                                                    )
                                                    .child(div().min_w_0().truncate().child(title)),
                                            )
                                            .when(self.sidebar.selected_nav == "chat", |trow| {
                                                trow.child(
                                                    div().flex_shrink_0().child(
                                                        icon_button(
                                                            "header-rename-session",
                                                            self.tr("重命名会话", "Rename thread"),
                                                            Glyph::SquarePen,
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.start_rename_conversation(
                                                                    &rename_sid,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                    ),
                                                )
                                            })
                                            .child(crate::ui_primitives::window_drag_spacer()),
                                    )
                                })
                                .when(self.native_ui.live_skill_recorder.is_recording(), |row| {
                                    let steps = self.native_ui.live_skill_recorder.step_count();
                                    let lbl = if self.language == Language::Chinese {
                                        format!("● 录制技能中 ({steps}) · 点击停止")
                                    } else {
                                        format!("● Recording Skill ({steps}) · Stop")
                                    };
                                    row.child(
                                        Button::new("header-live-skill-rec-pill")
                                            .danger()
                                            .xsmall()
                                            .h(px(22.))
                                            .px(px(8.))
                                            .rounded_full()
                                            .child(lbl)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_live_skill_recording_action(window, cx);
                                            })),
                                    )
                                })
                                .when(
                                    chrome.sandbox_pill
                                        && cnx_runtime::is_sandbox_degraded(
                                            self.effective_sandbox_config(),
                                        ),
                                    |row| {
                                        row.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .bg(rgba(c.destructive_surface))
                                                .text_size(px(11.))
                                                .whitespace_nowrap()
                                                .text_color(rgb(c.workflow_error))
                                                .child(self.tr("沙箱已降级", "Sandbox Degraded")),
                                        )
                                    },
                                )
                                .when(sb_overridden_to_full, |row| {
                                    let sb_lbl = if sb_pill_full_label {
                                        self.tr("⚠ 无沙箱隔离", "⚠ Sandbox Overridden")
                                    } else {
                                        self.tr("⚠ 无沙箱", "⚠ No Sandbox")
                                    };
                                    row.child(
                                        div().flex_shrink_0().child(
                                            Button::new("header-sandbox-overridden-pill")
                                                .ghost()
                                                .xsmall()
                                                .h(px(22.))
                                                .px(px(if sb_pill_full_label { 8. } else { 6. }))
                                                .rounded_full()
                                                .bg(rgba(c.destructive_surface))
                                                .tooltip(self.tr(
                                                    "当前执行策略已覆盖沙箱为完全访问模式（无隔离保护），点击查看安全与沙箱设置",
                                                    "Sandbox isolation is overridden to Full Access; click to review security settings",
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_medium()
                                                        .whitespace_nowrap()
                                                        .text_color(rgb(c.workflow_error))
                                                        .child(sb_lbl),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                this.overlay_ui.side_pane_full_view = false;
                                                this.settings_ui.show_settings = true;
                                                this.settings_ui.settings_section =
                                                    crate::ui_primitives::SettingsSection::General;
                                                    this.settings_ui.general_category_filter = 2;
                                                    cx.notify();
                                                })),
                                        ),
                                    )
                                })

                                .when_some(
                                    header_branch.clone().filter(|_| has_messages && chrome.context_pills),
                                    |row, branch| {
                                        let ws_tip = header_ws_full.clone();
                                        row.child(
                                            header_context_pill_row().child(
                                                div()
                                                    .id("header-git-branch-pill")
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .max_w(px(150.))
                                                    .px(px(7.))
                                                    .py(px(2.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgba(c.card_border))
                                                    .bg(rgba(c.card_user_bg))
                                                    .tooltip(move |window, cx| {
                                                        gpui_kit::component::tooltip::Tooltip::new(
                                                            ws_tip.clone(),
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .child(
                                                        Icon::new(Glyph::GitBranch)
                                                            .size(px(11.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .flex_shrink_0(),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(px(11.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(branch),
                                                    ),
                                            ),
                                        )
                                    },
                                )
                                .when(
                                    self.gh.code_review_remote_available
                                        && chrome.context_pills
                                        && self.sidebar.selected_nav != "code_review",
                                    |row| {
                                        row.child(
                                            Button::new("header-pr-mr-entry")
                                                .ghost()
                                                .xsmall()
                                                .h(px(22.))
                                                .px(px(7.))
                                                .rounded_full()
                                                .icon(Glyph::GitPullRequest)
                                                .child(self.tr("PR / MR", "PR / MR"))
                                                .on_click(cx.listener(
                                                    |this, _, window, cx| {
                                                        this.open_code_review_workbench_action(
                                                            window, cx,
                                                        );
                                                    },
                                                )),
                                        )
                                    },
                                )
                                .when(
                                    chrome.context_pills
                                        && (self.session.worktree_branch.is_some()
                                            || self.session.worktree_path.is_some()),
                                    |row| {
                                        let has_named_branch =
                                            self.session.worktree_branch.is_some();
                                        let wt_label = self
                                            .session
                                            .worktree_branch
                                            .clone()
                                            .unwrap_or_else(|| {
                                                self.tr("独立 Worktree", "Detached Worktree")
                                                    .to_string()
                                            });
                                        let busy = self.is_executing;
                                        let clean_lbl = self.tr("清理此 Worktree", "Clean up worktree");
                                        row.child(
                                            div()
                                                .id("header-worktree-pill")
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgba(c.card_border))
                                                .bg(rgba(c.card_user_bg))
                                                .child(
                                                    Icon::new(Glyph::GitBranch)
                                                        .size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .flex_shrink_0(),
                                                )
                                                .child(
                                                    div()
                                                        .max_w(px(120.))
                                                        .truncate()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(wt_label),
                                                )
                                                .child({
                                                    let app = cx.entity().downgrade();
                                                    let is_zh = self.language == Language::Chinese;
                                                    Button::new("worktree-apply-btn")
                                                        .ghost()
                                                        .small()
                                                        .h(px(20.))
                                                        .px(px(6.))
                                                        .disabled(busy)
                                                        .tooltip(self.tr(
                                                            "移交 Worktree 修改回本地工作区、创建分支或清理",
                                                            "Hand off worktree changes to local checkout, create branch, or clean up",
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .child(self.tr("移交本地 ▾", "Hand off ▾")),
                                                        )
                                                        .dropdown_menu_with_anchor(
                                                            Anchor::TopLeft,
                                                            move |menu, _, _| {
                                                                let app_handoff = app.clone();
                                                                let handoff_lbl = if is_zh {
                                                                    "一键移交改动并切回本地工作区"
                                                                } else {
                                                                    "Hand off changes & switch to Local"
                                                                };
                                                                let mut m = menu.item(
                                                                    PopupMenuItem::new(handoff_lbl)
                                                                        .on_click(move |_, _, cx| {
                                                                            let _ = app_handoff.update(
                                                                                cx,
                                                                                |this, cx| {
                                                                                    this.handoff_active_worktree_to_local_action(
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        }),
                                                                );
                                                                if !has_named_branch {
                                                                    let app_branch = app.clone();
                                                                    let br_lbl = if is_zh {
                                                                        "在此 Worktree 创建并检出分支"
                                                                    } else {
                                                                        "Create branch in Worktree"
                                                                    };
                                                                    m = m.item(
                                                                        PopupMenuItem::new(br_lbl)
                                                                            .on_click(move |_, _, cx| {
                                                                                let _ = app_branch.update(
                                                                                    cx,
                                                                                    |this, cx| {
                                                                                        this.create_branch_in_active_worktree_action(
                                                                                            None,
                                                                                            cx,
                                                                                        );
                                                                                    },
                                                                                );
                                                                            }),
                                                                    );
                                                                } else {
                                                                    let strategies = [
                                                                        (
                                                                            cnx_runtime::worktree::WorktreeMergeStrategy::ApplyPatch,
                                                                            if is_zh {
                                                                                "补丁应用到本地工作区 (保留未提交)"
                                                                            } else {
                                                                                "Apply as unstaged patch"
                                                                            },
                                                                        ),
                                                                        (
                                                                            cnx_runtime::worktree::WorktreeMergeStrategy::SquashCommit,
                                                                            if is_zh {
                                                                                "Squash 合并为单次提交"
                                                                            } else {
                                                                                "Squash & Commit"
                                                                            },
                                                                        ),
                                                                        (
                                                                            cnx_runtime::worktree::WorktreeMergeStrategy::MergeCommit,
                                                                            if is_zh {
                                                                                "Merge Commit 保留分支历史"
                                                                            } else {
                                                                                "Merge Commit (--no-ff)"
                                                                            },
                                                                        ),
                                                                    ];
                                                                    m = m.separator();
                                                                    for (strategy, label) in strategies {
                                                                        let app = app.clone();
                                                                        m = m.item(
                                                                            PopupMenuItem::new(label)
                                                                                .on_click(
                                                                                    move |_, _, cx| {
                                                                                        let _ = app
                                                                                            .update(
                                                                                                cx,
                                                                                                |this,
                                                                                                 cx| {
                                                                                                    this.merge_active_worktree(
                                                                                                        strategy,
                                                                                                        cx,
                                                                                                    );
                                                                                                },
                                                                                            );
                                                                                    },
                                                                                ),
                                                                        );
                                                                    }
                                                                }
                                                                let app_clean = app.clone();
                                                                m.separator().item(
                                                                    PopupMenuItem::new(clean_lbl)
                                                                        .on_click(move |_, _, cx| {
                                                                            let _ = app_clean.update(
                                                                                cx,
                                                                                |this, cx| {
                                                                                    this.cleanup_active_worktree(
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        }),
                                                                )
                                                            },
                                                        )
                                                }),
                                        )
                                    },
                                )
                                .when_some(
                                    self.session
                                        .remote_sandbox_id
                                        .clone()
                                        .filter(|_| chrome.context_pills),
                                    |row, remote_id| {
                                        let short_id: String = remote_id.chars().take(10).collect();
                                        row.child(
                                            div()
                                                .id("header-remote-pill")
                                                .h_flex()
                                                .items_center()
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgba(c.card_border))
                                                .bg(rgba(c.card_user_bg))
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(c.accent_green))
                                                        .child(format!("Remote · {short_id}")),
                                                ),
                                        )
                                    },
                                )
                                .when(
                                    chrome.context_pills
                                        && self.session.remote_sandbox_id.is_none()
                                        && self.effective_direct_remote().enabled
                                        && !self.effective_direct_remote().target.trim().is_empty(),
                                    |row| {
                                        let eff = self.effective_direct_remote();
                                        let scoped = self
                                            .project_overrides
                                            .direct_remote_override
                                            .is_some();
                                        let label = format!(
                                            "{}{}: {} ⇄",
                                            if scoped { "[Proj] " } else { "" },
                                            eff.mode.label(),
                                            eff.target.trim()
                                        );
                                        row.child(
                                            div()
                                                .id("header-direct-remote-pill")
                                                .cursor_pointer()
                                                .h_flex()
                                                .items_center()
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgba(c.card_border))
                                                .bg(rgba(c.card_user_bg))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.handoff_thread_local_ssh_action(cx);
                                                }))
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(c.accent_green))
                                                        .child(label),
                                                ),
                                        )
                                    },
                                )
                                .when(
                                    chrome.context_pills && {
                                        let bg_runs = self
                                            .active_runs
                                            .keys()
                                            .filter(|id| *id != &self.session.id)
                                            .count();
                                        let app_n = self
                                            .active_runs
                                            .values()
                                            .filter(|r| r.pending_approval.is_some())
                                            .count();
                                        app_n > 0 || bg_runs > 0
                                    },
                                    |row| {
                                        let run_n = self.active_runs.len();
                                        let app_n = self
                                            .active_runs
                                            .values()
                                            .filter(|r| r.pending_approval.is_some())
                                            .count();
                                        row.child(
                                            Button::new("header-bg-activity-pill")
                                                .ghost()
                                                .xsmall()
                                                .h(px(22.))
                                                .px(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(if app_n > 0 {
                                                            rgb(c.workflow_active)
                                                        } else {
                                                            rgb(c.accent_green)
                                                        })
                                                        .child(if app_n > 0 {
                                                            format!("Run: {run_n} · Wait: {app_n}")
                                                        } else {
                                                            format!("Run: {run_n}")
                                                        }),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.sidebar.sidebar_status_filter =
                                                        if app_n > 0 {
                                                            SidebarStatusFilter::NeedsApproval
                                                        } else {
                                                            SidebarStatusFilter::Running
                                                        };
                                                    cx.notify();
                                                })),
                                        )
                                    },
                                )
                        }),
                    )
                    // Monorepo Package Scope Pill, Local Environment Quick-Config & 1-Click Skill Crystallize
                    .when(!compact && !self.is_standalone_active_workspace(), |bar| {
                        thread_local! {
                            static MONOREPO_PKGS_CACHE: std::cell::RefCell<
                                Option<(PathBuf, u64, Vec<cnx_runtime::monorepo::MonorepoPackage>)>,
                            > = const { std::cell::RefCell::new(None) };
                        }
                        let active_dir = self.active_workspace_dir();
                        let bucket = desktop_state::now() / 15;
                        let pkgs = MONOREPO_PKGS_CACHE.with(|slot| {
                            let mut guard = slot.borrow_mut();
                            if let Some((cached_dir, cached_b, cached_pkgs)) = guard.as_ref() {
                                if cached_dir == &active_dir && *cached_b == bucket {
                                    return cached_pkgs.clone();
                                }
                            }
                            let found = cnx_runtime::monorepo::discover_monorepo_packages(&active_dir);
                            *guard = Some((active_dir.clone(), bucket, found.clone()));
                            found
                        });
                        let is_zh = self.language == Language::Chinese;
                        let cur_scope = self.session.package_scope.clone();
                        let bar = if !pkgs.is_empty() {
                            let scope_app = cx.entity().downgrade();
                            let scope_lbl = cur_scope
                                .as_deref()
                                .and_then(|rel| pkgs.iter().find(|p| p.rel_path == rel))
                                .map(|p| p.name.clone())
                                .or_else(|| cur_scope.clone())
                                .unwrap_or_else(|| self.tr("全仓", "All pkgs").to_string());
                            bar.child(
                                Button::new("hdr-monorepo-scope-pill")
                                    .ghost()
                                    .small()
                                    .h(px(28.))
                                    .px(px(7.))
                                    .rounded(px(8.))
                                    .selected(cur_scope.is_some())
                                    .tooltip(self.tr(
                                        "聚焦 Monorepo 子包作用域（自动优先 @文件、子包 AGENTS.md 与终端目录）",
                                        "Focus Monorepo sub-package scope (@file rank, local AGENTS.md, and PTY cwd)",
                                    ))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .text_size(self.ui_text(11.5))
                                            .text_color(if cur_scope.is_some() {
                                                gpui::Hsla::from(rgb(c.link))
                                            } else {
                                                gpui::Hsla::from(rgba(c.foreground_subtle))
                                            })
                                            .child(Icon::new(Glyph::Folder).size(px(12.)))
                                            .child(scope_lbl),
                                    )
                                    .dropdown_menu_with_anchor(
                                        Anchor::TopRight,
                                        move |mut menu, _, _| {
                                            let all_app = scope_app.clone();
                                            let all_lbl = if is_zh {
                                                "全仓作用域 (All Workspace)"
                                            } else {
                                                "All Workspace Packages"
                                            };
                                            menu = menu
                                                .item(
                                                    PopupMenuItem::new(all_lbl)
                                                        .checked(cur_scope.is_none())
                                                        .on_click(move |_, _, cx| {
                                                            let _ = all_app.update(cx, |this, cx| {
                                                                this.set_session_package_scope(None, cx);
                                                            });
                                                        }),
                                                )
                                                .separator();
                                            for pkg in pkgs.iter().take(24) {
                                                let item_app = scope_app.clone();
                                                let rel = pkg.rel_path.clone();
                                                let checked = cur_scope.as_deref() == Some(rel.as_str());
                                                let lbl = format!("{} ({})", pkg.name, pkg.rel_path);
                                                menu = menu.item(
                                                    PopupMenuItem::new(lbl)
                                                        .checked(checked)
                                                        .on_click(move |_, _, cx| {
                                                            let next_rel = rel.clone();
                                                            let _ = item_app.update(cx, |this, cx| {
                                                                this.set_session_package_scope(
                                                                    Some(next_rel),
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                );
                                            }
                                            menu
                                        },
                                    ),
                            )
                        } else {
                            bar
                        };
                        bar
                    })
                    // Official Local Environment Actions (explicit `.codex/environment.toml` only)
                    .when(!compact && !self.is_standalone_active_workspace(), |bar| {
                        thread_local! {
                            static ENV_ACTIONS_CACHE: std::cell::RefCell<
                                Option<(PathBuf, u64, Vec<cnx_runtime::worktree::LocalEnvironmentAction>)>,
                            > = const { std::cell::RefCell::new(None) };
                        }
                        let active_dir = self.active_workspace_dir();
                        let bucket = desktop_state::now() / 10;
                        let actions = ENV_ACTIONS_CACHE.with(|slot| {
                            let mut guard = slot.borrow_mut();
                            if let Some((cached_dir, cached_bucket, cached_acts)) = guard.as_ref() {
                                if cached_dir == &active_dir && *cached_bucket == bucket {
                                    return cached_acts.clone();
                                }
                            }
                            let loaded = if active_dir.join(".codex/environment.toml").is_file() {
                                cnx_runtime::worktree::load_or_detect_local_environment_actions(&active_dir)
                            } else {
                                Vec::new()
                            };
                            *guard = Some((active_dir.clone(), bucket, loaded.clone()));
                            loaded
                        });
                        if actions.is_empty() {
                            bar
                        } else {
                            bar.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(3.))
                                    .children(actions.into_iter().take(2).enumerate().map(
                                        |(idx, act)| {
                                            let cmd = act.command.clone();
                                            let tip = format!("{} ({})", act.command, active_dir.display());
                                            let glyph = if act.icon.eq_ignore_ascii_case("test")
                                                || act.label.eq_ignore_ascii_case("test")
                                            {
                                                Glyph::Check
                                            } else {
                                                Glyph::Play
                                            };
                                            Button::new(format!("hdr-env-act-{idx}"))
                                                .ghost()
                                                .small()
                                                .h(px(28.))
                                                .px(px(7.))
                                                .rounded(px(8.))
                                                .tooltip(tip)
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap(px(4.))
                                                        .text_size(self.ui_text(11.5))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(Icon::new(glyph).size(px(12.)))
                                                        .child(act.label),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.run_saved_terminal_action(cmd.clone(), cx);
                                                }))
                                        },
                                    )),
                            )
                        }
                    })
                    // Official Split `Open` Control: 1-click opens active Local/Worktree in preferred IDE, `▾` switches target
                    .child({
                        let is_zh = self.language == Language::Chinese;
                        let targets = crate::open_external::cached_available_targets();
                        let primary_target = self
                            .preferences
                            .preferred_open_target
                            .as_deref()
                            .and_then(crate::open_external::ExternalTarget::from_key)
                            .filter(|t| targets.contains(t))
                            .or_else(|| targets.first().copied())
                            .unwrap_or(crate::open_external::ExternalTarget::Finder);
                        let primary_short = primary_target.short_label(is_zh);
                        let app = cx.entity().downgrade();
                        div()
                            .h_flex()
                            .items_center()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .child(
                                Button::new("open-external-primary")
                                    .ghost()
                                    .small()
                                    .h(px(26.))
                                    .px(px(7.))
                                    .rounded_l(px(7.))
                                    .rounded_r(px(0.))
                                    .tooltip(format!(
                                        "{}: {}",
                                        self.tr("打开当前目录", "Open checkout in"),
                                        primary_target.label(is_zh)
                                    ))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .text_size(self.ui_text(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(Icon::new(Glyph::Folder).size(px(13.5)))
                                            .when(!compact, |row| row.child(primary_short)),
                                    )
                                    .on_click(cx.listener(move |this, _, cx_win, cx| {
                                        let _ = cx_win;
                                        let path = this.active_workspace_dir();
                                        if let Err(err) = crate::open_external::open_workspace_in(
                                            primary_target,
                                            &path,
                                        ) {
                                            this.run_error = Some(err.to_string());
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(div().w(px(1.)).h(px(16.)).bg(rgba(c.card_border)))
                            .child(
                                Button::new("open-external-menu")
                                    .ghost()
                                    .small()
                                    .h(px(26.))
                                    .w(px(22.))
                                    .p_0()
                                    .rounded_l(px(0.))
                                    .rounded_r(px(7.))
                                    .tooltip(self.tr("切换默认打开方式", "Choose default Open target"))
                                    .accessibility_label(self.tr("打开方式", "Open in"))
                                    .child(
                                        Icon::new(Glyph::ChevronDown)
                                            .size(px(11.5))
                                            .text_color(rgba(c.foreground_subtle)),
                                    )
                                    .dropdown_menu_with_anchor(
                                        Anchor::TopRight,
                                        move |mut menu, _, _| {
                                            for target in &targets {
                                                let target = *target;
                                                let app = app.clone();
                                                menu = menu.item(
                                                    PopupMenuItem::new(target.label(is_zh))
                                                        .checked(target == primary_target)
                                                        .on_click(move |_, _, cx| {
                                                            let _ = app.update(cx, |this, cx| {
                                                                this.preferences
                                                                    .preferred_open_target =
                                                                    Some(target.key().to_string());
                                                                this.schedule_save(cx);
                                                                let path =
                                                                    this.active_workspace_dir();
                                                                if let Err(err) =
                                                                    crate::open_external::open_workspace_in(
                                                                        target, &path,
                                                                    )
                                                                {
                                                                    this.run_error =
                                                                        Some(err.to_string());
                                                                }
                                                                cx.notify();
                                                            });
                                                        }),
                                                );
                                            }
                                            menu
                                        },
                                    ),
                            )
                    })
                    .when(has_messages, |row| {
                        row.child(
                            icon_button(
                                "find-in-thread-btn",
                                self.tr("在当前会话中查找 (Ctrl+F / ⌘F)", "Find in thread"),
                                Glyph::Search,
                            )
                            .selected(self.aux_ui.thread_find_open)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_thread_find(window, cx);
                            })),
                        )
                    })
                    .child({
                        let logs_open = self.terminal_ui.terminal_visible;
                        let logs_tip = if logs_open {
                            self.tr("关闭命令与日志", "Close Commands & Logs")
                        } else {
                            self.tr("打开命令与日志", "Open Commands & Logs")
                        };
                        let logs_lbl = if compact {
                            self.tr("日志", "Logs")
                        } else {
                            self.tr("命令与日志", "Commands & Logs")
                        };
                        Button::new("toggle-terminal")
                            .ghost()
                            .small()
                            .h(px(28.))
                            .px(px(7.))
                            .rounded(px(8.))
                            .selected(logs_open)
                            .tooltip(logs_tip)
                            .accessibility_label(logs_tip)
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(self.ui_text(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(Icon::new(Glyph::Terminal).size(px(13.5)))
                                    .child(logs_lbl),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_terminal(cx)))
                    })
                    .child({
                        let pane_open = self.review_ui.review_visible
                            || self.workflow_pane_active()
                            || (self.artifact_visible && self.artifact_pane.is_some());
                        let glyph = if pane_open {
                            Glyph::PanelRightClose
                        } else {
                            Glyph::PanelRightOpen
                        };
                        let tip = if self.workflow_pane_active() {
                            self.tr("收起工作流侧栏", "Close workflow side pane")
                        } else {
                            self.tr("变更审查 / 文件侧栏", "Toggle side panel")
                        };
                        let add_n = self.review.total_additions;
                        let del_n = self.review.total_deletions;
                        let files_n = self.review.files.len();
                        let show_diff_badge = !compact
                            && !self.workflow_pane_active()
                            && (add_n > 0 || del_n > 0 || files_n > 0);
                        if show_diff_badge {
                            Button::new("toggle-review")
                                .ghost()
                                .small()
                                .h(px(28.))
                                .px(px(8.))
                                .rounded(px(8.))
                                .selected(pane_open)
                                .tooltip(tip)
                                .accessibility_label(tip)
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .when(add_n > 0 || del_n > 0, |row| {
                                            row.child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(3.))
                                                    .child(crate::brand_icons::flip_metric_delta(
                                                        "hdr-review",
                                                        "+",
                                                        add_n,
                                                        c.accent_green,
                                                        px(11.5),
                                                        self.preferences.reduced_motion,
                                                    ))
                                                    .child(crate::brand_icons::flip_metric_delta(
                                                        "hdr-review",
                                                        "-",
                                                        del_n,
                                                        c.workflow_error,
                                                        px(11.5),
                                                        self.preferences.reduced_motion,
                                                    )),
                                            )
                                        })
                                        .when(add_n == 0 && del_n == 0 && files_n > 0, |row| {
                                            row.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_medium()
                                                    .font_features(crate::theme::tabular_nums())
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(format!("{files_n}")),
                                            )
                                        })
                                        .child(
                                            Icon::new(glyph)
                                                .size(px(15.))
                                                .text_color(rgba(c.foreground_subtle)),
                                        ),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if this.workflow_pane_active() {
                                        this.close_workflow_pane(window, cx);
                                    } else {
                                        this.toggle_review(window, cx);
                                    }
                                }))
                                .into_any_element()
                        } else {
                            icon_button("toggle-review", tip, glyph)
                                .selected(pane_open)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if this.workflow_pane_active() {
                                        this.close_workflow_pane(window, cx);
                                    } else {
                                        this.toggle_review(window, cx);
                                    }
                                }))
                                .into_any_element()
                        }
                    })
                    .child({
                        let is_zh = self.language == Language::Chinese;
                        let can_crystallize = self
                            .session
                            .messages
                            .iter()
                            .any(|m| m.role == cnx_runtime::Role::User)
                            && self
                                .session
                                .messages
                                .iter()
                                .any(|m| m.role == cnx_runtime::Role::Assistant);
                        let wb_mode_cur = self.preferences.workbench_mode;
                        let zen_active = !self.sidebar.sidebar_visible
                            && !self.review_ui.review_visible
                            && self.aux_ui.conversation_only_saved_chrome.is_some();
                        let lang = self.language;
                        let app = cx.entity().downgrade();
                        let outline_open = self.aux_ui.thread_outline_open;
                        let notes_open = self.aux_ui.thread_notes_open;
                        let side_chat_open = self.aux_ui.side_chat_open;
                        let is_split = self.aux_ui.split_session_id.is_some();
                        let errors_only = self.aux_ui.tool_errors_only_filter;
                        let view_filter = self.transcript_ui.thread_view_filter;
                        let unread = self.activity.activity_unread;
                        let can_handoff_wt = self.session.worktree_branch.is_none()
                            && !self.review.files.is_empty()
                            && !self.is_executing
                            && !self.ws_ops.worktree_loading;

                        Button::new("header-more-menu")
                            .ghost()
                            .small()
                            .h(px(28.))
                            .w(px(28.))
                            .p_0()
                            .rounded(px(8.))
                            .tooltip(self.tr("会话工具与更多操作", "Session Tools & More"))
                            .accessibility_label(self.tr("更多操作", "More actions"))
                            .child(
                                div()
                                    .relative()
                                    .h_flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(Glyph::Ellipsis)
                                            .size(px(15.))
                                            .text_color(rgba(c.foreground_subtle)),
                                    )
                                    .when(more_has_active_badge, |el| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .top(px(-2.))
                                                .right(px(-3.))
                                                .w(px(6.))
                                                .h(px(6.))
                                                .rounded_full()
                                                .bg(rgb(c.link)),
                                        )
                                    }),
                            )
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                let mut m = menu;
                                let app_wb = app.clone();
                                let wb_menu_lbl = match (is_zh, wb_mode_cur) {
                                    (true, cnx_runtime::WorkbenchMode::Coding) => {
                                        "切换为办公研究模式 (Ctrl+Shift+E)"
                                    }
                                    (true, cnx_runtime::WorkbenchMode::OfficeResearch) => {
                                        "✓ 办公研究模式（点击切回研发模式）"
                                    }
                                    (false, cnx_runtime::WorkbenchMode::Coding) => {
                                        "Switch to Office & Research Mode"
                                    }
                                    (false, cnx_runtime::WorkbenchMode::OfficeResearch) => {
                                        "✓ Office & Research Mode (Switch to Coding)"
                                    }
                                };
                                m = m.item(PopupMenuItem::new(wb_menu_lbl).on_click(
                                    move |_, _, cx| {
                                        let _ = app_wb.update(cx, |this, cx| {
                                            let next = match this.preferences.workbench_mode {
                                                cnx_runtime::WorkbenchMode::Coding => {
                                                    cnx_runtime::WorkbenchMode::OfficeResearch
                                                }
                                                cnx_runtime::WorkbenchMode::OfficeResearch => {
                                                    cnx_runtime::WorkbenchMode::Coding
                                                }
                                            };
                                            this.set_workbench_mode_action(next, cx);
                                        });
                                    },
                                ));
                                let app_zen = app.clone();
                                let zen_lbl = match (is_zh, zen_active) {
                                    (true, true) => "✓ 纯对话专注模式",
                                    (true, false) => "纯对话专注模式",
                                    (false, true) => "✓ Conversation-Only Focus",
                                    (false, false) => "Conversation-Only Focus",
                                };
                                m = m.item(PopupMenuItem::new(zen_lbl).on_click(
                                    move |_, _, cx| {
                                        let _ = app_zen.update(cx, |this, cx| {
                                            this.toggle_conversation_only_mode(cx);
                                        });
                                    },
                                ));
                                if can_crystallize {
                                    let app_cryst = app.clone();
                                    let cryst_lbl = if is_zh {
                                        "提炼当前会话为项目技能"
                                    } else {
                                        "Save Session as Project Skill"
                                    };
                                    m = m.item(PopupMenuItem::new(cryst_lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = app_cryst.update(cx, |this, cx| {
                                                let _ = this.crystallize_active_session_to_skill_action(
                                                    cnx_runtime::skill_crystallizer::SkillSaveScope::WorkspaceShared,
                                                    None,
                                                    cx,
                                                );
                                            });
                                        },
                                    ));
                                }
                                let app_env = app.clone();
                                let env_lbl = if is_zh {
                                    "配置本地环境 (.codex/environment.toml)"
                                } else {
                                    "Configure Local Environment"
                                };
                                m = m.item(PopupMenuItem::new(env_lbl).on_click(
                                    move |_, window, cx| {
                                        let _ = app_env.update(cx, |this, cx| {
                                            this.toggle_local_env_editor(window, cx);
                                        });
                                    },
                                ));
                                let app_audit = app.clone();
                                let audit_lbl = if is_zh {
                                    "界面与无障碍规范巡检 (/design-check)"
                                } else {
                                    "Design & Accessibility Audit"
                                };
                                m = m
                                    .item(PopupMenuItem::new(audit_lbl).on_click(
                                        move |_, window, cx| {
                                            let _ = app_audit.update(cx, |this, cx| {
                                                this.run_workspace_design_audit_action(
                                                    false,
                                                    Some(window),
                                                    cx,
                                                );
                                            });
                                        },
                                    ))
                                    .separator();
                                if has_messages {
                                    let app_outline = app.clone();
                                    let outline_lbl = match (is_zh, outline_open) {
                                        (true, true) => "✓ 会话回合目录",
                                        (true, false) => "会话回合目录",
                                        (false, true) => "✓ Turn Outline",
                                        (false, false) => "Turn Outline",
                                    };
                                    m = m.item(PopupMenuItem::new(outline_lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = app_outline.update(cx, |this, cx| {
                                                this.aux_ui.thread_outline_open =
                                                    !this.aux_ui.thread_outline_open;
                                                cx.notify();
                                            });
                                        },
                                    ));

                                    let app_notes = app.clone();
                                    let notes_lbl = match (is_zh, notes_open || has_note) {
                                        (true, true) => "✓ 会话 Markdown 便签",
                                        (true, false) => "会话 Markdown 便签",
                                        (false, true) => "✓ Thread Notes",
                                        (false, false) => "Thread Notes",
                                    };
                                    m = m.item(PopupMenuItem::new(notes_lbl).on_click(
                                        move |_, window, cx| {
                                            let _ = app_notes.update(cx, |this, cx| {
                                                this.toggle_thread_notes_action(window, cx);
                                            });
                                        },
                                    ));

                                    let app_fork_wt = app.clone();
                                    let fork_wt_lbl = if is_zh {
                                        "分叉会话到独立 Worktree"
                                    } else {
                                        "Fork Chat into New Worktree"
                                    };
                                    m = m.item(PopupMenuItem::new(fork_wt_lbl).on_click(
                                        move |_, window, cx| {
                                            let _ = app_fork_wt.update(cx, |this, cx| {
                                                let sid = this.session.id.clone();
                                                this.fork_conversation_into_worktree(
                                                    &sid, window, cx,
                                                );
                                            });
                                        },
                                    ));

                                    let app_expand = app.clone();
                                    let expand_lbl = match (is_zh, any_expanded) {
                                        (true, true) => "收起全部工具卡片",
                                        (true, false) => "展开全部工具卡片",
                                        (false, true) => "Collapse All Tool Cards",
                                        (false, false) => "Expand All Tool Cards",
                                    };
                                    m = m.item(PopupMenuItem::new(expand_lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = app_expand.update(cx, |this, cx| {
                                                if any_expanded {
                                                    this.collapse_all_thread_tools_action(cx);
                                                } else {
                                                    this.expand_all_thread_tools_action(cx);
                                                }
                                            });
                                        },
                                    ));

                                    let app_err = app.clone();
                                    let err_lbl = match (is_zh, errors_only) {
                                        (true, true) => "✓ 仅显示报错工具",
                                        (true, false) => "仅显示报错工具",
                                        (false, true) => "✓ Failed Tools Only",
                                        (false, false) => "Failed Tools Only",
                                    };
                                    m = m.item(PopupMenuItem::new(err_lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = app_err.update(cx, |this, cx| {
                                                this.toggle_tool_errors_only_action(cx);
                                            });
                                        },
                                    ));

                                    let app_filter = app.clone();
                                    let filter_lbl = match (is_zh, view_filter) {
                                        (true, ThreadViewFilter::All) => "消息视图过滤：全部",
                                        (true, ThreadViewFilter::PinnedOnly) => "✓ 消息视图过滤：仅已固定",
                                        (true, ThreadViewFilter::CodeOnly) => "✓ 消息视图过滤：仅含代码",
                                        (false, ThreadViewFilter::All) => "View Filter: All",
                                        (false, ThreadViewFilter::PinnedOnly) => "✓ View Filter: Pinned Only",
                                        (false, ThreadViewFilter::CodeOnly) => "✓ View Filter: Code Only",
                                    };
                                    m = m.item(PopupMenuItem::new(filter_lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = app_filter.update(cx, |this, cx| {
                                                this.cycle_thread_view_filter_action(cx);
                                            });
                                        },
                                    ));

                                    let app_title = app.clone();
                                    m = m.item(
                                        PopupMenuItem::new(if is_zh {
                                            "本地智能生成标题"
                                        } else {
                                            "Auto-Generate Title"
                                        })
                                        .on_click(move |_, _, cx| {
                                            let _ = app_title.update(cx, |this, cx| {
                                                this.auto_title_active_session_action(cx);
                                            });
                                        }),
                                    );
                                    m = m.separator();
                                }

                                let app_side = app.clone();
                                let side_lbl = match (is_zh, side_chat_open) {
                                    (true, true) => "✓ 临时侧边问答 (/side)",
                                    (true, false) => "临时侧边问答 (/side)",
                                    (false, true) => "✓ Side-Chat (/side)",
                                    (false, false) => "Side-Chat (/side)",
                                };
                                m = m.item(PopupMenuItem::new(side_lbl).on_click(
                                    move |_, window, cx| {
                                        let _ = app_side.update(cx, |this, cx| {
                                            this.toggle_side_chat(window, cx);
                                        });
                                    },
                                ));

                                if has_messages {
                                    let app_split = app.clone();
                                    let split_lbl = match (is_zh, is_split) {
                                        (true, true) => "✓ 双线程分屏视图",
                                        (true, false) => "双线程分屏视图",
                                        (false, true) => "✓ Split-Pane Thread",
                                        (false, false) => "Split-Pane Thread",
                                    };
                                    m = m.item(PopupMenuItem::new(split_lbl).on_click(
                                        move |_, _, cx| {
                                            let _ = app_split.update(cx, |this, cx| {
                                                let target = this
                                                    .aux_ui
                                                    .split_session_id
                                                    .clone()
                                                    .unwrap_or_else(|| this.session.id.clone());
                                                this.toggle_split_pane_session(target, cx);
                                            });
                                        },
                                    ));

                                    let app_pop = app.clone();
                                    m = m.item(
                                        PopupMenuItem::new(if is_zh {
                                            "弹出实时独立窗口"
                                        } else {
                                            "Pop Out Live Window"
                                        })
                                        .on_click(move |_, _, cx| {
                                            let _ = app_pop.update(cx, |this, cx| {
                                                this.popout_session_live(
                                                    this.session.id.clone(),
                                                    cx,
                                                );
                                            });
                                        }),
                                    );
                                }

                                let app_qa = app.clone();
                                m = m.item(
                                    PopupMenuItem::new(if is_zh {
                                        "Quick Ask 悬浮提问窗"
                                    } else {
                                        "Quick Ask Floating Window"
                                    })
                                    .on_click(move |_, _, cx| {
                                        crate::popout_window::open_quick_ask_window(
                                            app_qa.clone(),
                                            lang,
                                            cx,
                                        );
                                    }),
                                );

                                if can_handoff_wt {
                                    let app_wt = app.clone();
                                    m = m.item(
                                        PopupMenuItem::new(if is_zh {
                                            "移交未提交改动到隔离 Worktree"
                                        } else {
                                            "Move Changes to Isolated Worktree"
                                        })
                                        .on_click(move |_, _, cx| {
                                            let _ = app_wt.update(cx, |this, cx| {
                                                this.handoff_active_session_to_worktree(true, cx);
                                            });
                                        }),
                                    );
                                }

                                if has_messages {
                                    m = m.separator();
                                    let app_cli = app.clone();
                                    m = m.item(
                                        PopupMenuItem::new(if is_zh {
                                            "复制 CLI 终端续接命令"
                                        } else {
                                            "Copy cnx-cli Resume Command"
                                        })
                                        .on_click(move |_, _, cx| {
                                            let _ = app_cli.update(cx, |this, cx| {
                                                this.handoff_session_to_cli_action(cx);
                                            });
                                        }),
                                    );

                                    let app_md = app.clone();
                                    let app_js = app.clone();
                                    let app_html = app.clone();
                                    let app_gist = app.clone();
                                    m = m
                                        .item(
                                            PopupMenuItem::new(if is_zh {
                                                "导出 Markdown (.md)"
                                            } else {
                                                "Export Markdown (.md)"
                                            })
                                            .on_click(move |_, _, cx| {
                                                let _ = app_md.update(cx, |this, cx| {
                                                    this.export_active_session_markdown(cx);
                                                });
                                            }),
                                        )
                                        .item(
                                            PopupMenuItem::new(if is_zh {
                                                "导出独立 HTML (.html)"
                                            } else {
                                                "Export HTML Report (.html)"
                                            })
                                            .on_click(move |_, _, cx| {
                                                let _ = app_html.update(cx, |this, cx| {
                                                    this.export_active_session_html(cx);
                                                });
                                            }),
                                        )
                                        .item(
                                            PopupMenuItem::new(if is_zh {
                                                "导出 JSON (.json)"
                                            } else {
                                                "Export JSON (.json)"
                                            })
                                            .on_click(move |_, _, cx| {
                                                let _ = app_js.update(cx, |this, cx| {
                                                    this.export_active_session_json(cx);
                                                });
                                            }),
                                        )
                                        .item(
                                            PopupMenuItem::new(if is_zh {
                                                "分享为 GitHub Gist"
                                            } else {
                                                "Share as GitHub Gist"
                                            })
                                            .on_click(move |_, _, cx| {
                                                let _ = app_gist.update(cx, |this, cx| {
                                                    this.share_active_session_gist(cx);
                                                });
                                            }),
                                        );
                                    let app_share_ro = app.clone();
                                    let app_share_fork = app.clone();
                                    let app_stage_site = app.clone();
                                    m = m
                                        .separator()
                                        .item(
                                            PopupMenuItem::new(if is_zh {
                                                "导出脱敏分享包（只读 · 7 天有效）"
                                            } else {
                                                "Export DLP Share Bundle (View-Only · 7d TTL)"
                                            })
                                            .on_click(move |_, _, cx| {
                                                let _ = app_share_ro.update(cx, |this, cx| {
                                                    this.export_turn_selective_share_bundle_action(
                                                        cnx_app::github::ShareAccessMode::ViewOnly,
                                                        Some(168),
                                                        cx,
                                                    );
                                                });
                                            }),
                                        )
                                        .item(
                                            PopupMenuItem::new(if is_zh {
                                                "导出可复刻续聊分享包（自动密钥脱敏）"
                                            } else {
                                                "Export Forkable DLP Share Bundle"
                                            })
                                            .on_click(move |_, _, cx| {
                                                let _ = app_share_fork.update(cx, |this, cx| {
                                                    this.export_turn_selective_share_bundle_action(
                                                        cnx_app::github::ShareAccessMode::ForkAndContinue,
                                                        None,
                                                        cx,
                                                    );
                                                });
                                            }),
                                        )
                                        .item(
                                            PopupMenuItem::new(if is_zh {
                                                "生成零密钥静态预览站点目录"
                                            } else {
                                                "Stage Secret-Free Static Preview Site"
                                            })
                                            .on_click(move |_, _, cx| {
                                                let _ = app_stage_site.update(cx, |this, cx| {
                                                    this.stage_sanitized_static_preview_site_action(
                                                        cx,
                                                    );
                                                });
                                            }),
                                        );
                                }

                                let app_import_share = app.clone();
                                m = m.item(
                                    PopupMenuItem::new(if is_zh {
                                        "从剪贴板导入分享会话包"
                                    } else {
                                        "Import Shared Session Bundle from Clipboard"
                                    })
                                    .on_click(move |_, _, cx| {
                                        let _ = app_import_share.update(cx, |this, cx| {
                                            this.import_shared_bundle_from_clipboard_action(cx);
                                        });
                                    }),
                                );

                                m = m.separator();
                                let app_act = app.clone();
                                let act_lbl = if unread > 0 {
                                    if is_zh {
                                        format!("全局动态中心 ({unread})")
                                    } else {
                                        format!("Activity Center ({unread})")
                                    }
                                } else if is_zh {
                                    "全局动态中心".to_string()
                                } else {
                                    "Activity Center".to_string()
                                };
                                m = m.item(PopupMenuItem::new(act_lbl).on_click(move |_, _, cx| {
                                    let _ = app_act.update(cx, |this, cx| {
                                        this.toggle_activity_drawer_action(cx);
                                    });
                                }));

                                let app_keys = app.clone();
                                m = m.item(
                                    PopupMenuItem::new(if is_zh {
                                        "快捷键速查"
                                    } else {
                                        "Keyboard Shortcuts"
                                    })
                                    .on_click(move |_, _, cx| {
                                        let _ = app_keys.update(cx, |this, cx| {
                                            this.aux_ui.shortcuts_modal_open = true;
                                            cx.notify();
                                        });
                                    }),
                                );
                                m
                            })
                    })
                    .when(
                        self.is_executing && compact_header_controls_fit(viewport_width),
                        |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(12.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("运行中", "Running")),
                            )
                        },
                    ),
            )
            .when(!side_pane_shares_row, |hdr| {
                hdr.child(self.window_caption_controls(window, c))
            })
            .into_any_element()
    }
    pub(super) fn side_chat_drawer(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        div()
            .w(crate::ui_primitives::SIDE_CHAT_DRAWER_WIDTH)
            .flex_shrink_0()
            .h_full()
            .border_l_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.card_bg))
            .v_flex()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgba(c.card_border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(Icon::new(Glyph::MessageSquare).size(px(14.)).text_color(rgb(c.link)))
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_semibold()
                                    .child(self.tr("多标签侧边问答 (Side-Chat)", "Side-Chat")),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
                            .child(
                                Button::new("side-chat-new-tab")
                                    .ghost()
                                    .xsmall()
                                    .child("+")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.create_new_side_chat_tab(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("side-chat-insert")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.aux_ui.side_chat_messages.is_empty())
                                    .child(self.tr("插入主会话", "Insert"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.insert_side_chat_into_main(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("side-chat-clear")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("清空", "Clear"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_side_chat(cx);
                                    })),
                            )
                            .child(
                                icon_button("side-chat-close", self.tr("关闭", "Close"), Glyph::X)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_side_chat(window, cx);
                                    })),
                            ),
                    ),
            )
            .when(!self.preferences.side_chat_threads.is_empty(), |panel| {
                let active_id = self.aux_ui.active_side_chat_id.clone();
                let tabs_snapshot = self.preferences.side_chat_threads.clone();
                panel.child(
                    div()
                        .id("side-chat-tabs-bar")
                        .w_full()
                        .overflow_x_scroll()
                        .px_2()
                        .py(px(4.))
                        .border_b_1()
                        .border_color(rgba(c.card_border))
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .children(tabs_snapshot.into_iter().enumerate().map(|(t_idx, tab)| {
                            let is_active = active_id.as_deref() == Some(tab.id.as_str());
                            let tid_sel = tab.id.clone();
                            let tid_close = tab.id;
                            div()
                                .id(("side-chat-tab-pill", t_idx))
                                .cursor_pointer()
                                .px_2()
                                .py(px(2.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(if is_active {
                                    rgb(c.link)
                                } else {
                                    rgba(c.card_border)
                                })
                                .bg(if is_active {
                                    gpui::Hsla::from(rgba(c.card_user_bg))
                                } else {
                                    gpui::transparent_black()
                                })
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_side_chat_tab(tid_sel.clone(), window, cx);
                                }))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_medium()
                                        .text_color(if is_active {
                                            rgb(c.text_primary)
                                        } else {
                                            rgba(c.foreground_subtle)
                                        })
                                        .child(tab.title),
                                )
                                .child(
                                    div()
                                        .id(("side-chat-tab-x", t_idx))
                                        .px(px(2.))
                                        .text_size(px(10.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.close_side_chat_tab(tid_close.clone(), window, cx);
                                        }))
                                        .child("×"),
                                )
                        })),
                )
            })
            .child(
                div()
                    .id("side-chat-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .v_flex()
                    .p_3()
                    .gap_2()
                    .when(self.aux_ui.side_chat_messages.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr(
                                    "随时提问，不会污染当前主线程上下文或触发文件修改；可将回答一键插入主输入框。",
                                    "Ask quick questions without modifying your active thread context. Insert any useful answer back into main chat.",
                                )),
                        )
                    })
                    .children(self.aux_ui.side_chat_messages.iter().enumerate().map(|(idx, msg)| {
                        let is_user = msg.role == cnx_runtime::Role::User;
                        div()
                            .p_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(if is_user { rgba(c.card_user_bg) } else { rgb(c.root_bg) })
                            .v_flex()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_semibold()
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(if is_user { "You" } else { "Assistant" }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(18.))
                                    .text_color(rgb(c.text_primary))
                                    .child(gpui_kit::base::SelectableText::new(
                                        format!("side-msg-{idx}"),
                                        msg.content.clone(),
                                    )),
                            )
                    }))
                    .when_some(self.aux_ui.side_chat_error.clone(), |col, err| {
                        col.child(
                            div()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgba(c.destructive_surface))
                                .text_size(px(11.))
                                .text_color(rgb(c.workflow_error))
                                .child(err),
                        )
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .gap(px(6.))
                    .p_2()
                    .border_t_1()
                    .border_color(rgba(c.card_border))
                    .child(div().flex_1().child(Input::new(&self.aux_ui.side_chat_input)))
                    .child(
                        Button::new("side-chat-send")
                            .primary()
                            .small()
                            .disabled(self.aux_ui.side_chat_busy)
                            .child(if self.aux_ui.side_chat_busy {
                                self.tr("思考中", "...")
                            } else {
                                self.tr("发送", "Ask")
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send_side_chat_prompt(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn arm_greeting_refresh(&self, cx: &mut Context<Self>) {
        if self.scroll_ui.greeting_refresh.borrow().is_some() {
            return;
        }
        let (hour, minute, second, millis) = local_clock();
        let delay =
            std::time::Duration::from_millis(next_greeting_delay_ms(hour, minute, second, millis));
        *self.scroll_ui.greeting_refresh.borrow_mut() = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                *this.scroll_ui.greeting_refresh.borrow_mut() = None;
                cx.notify();
            });
        }));
    }

    pub(super) fn split_pane_thread(
        &self,
        _window: &mut Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(split_id) = self.aux_ui.split_session_id.clone() else {
            return div().into_any_element();
        };
        let split_session = self.session_ref(&split_id);
        let title = split_session
            .map(|s| s.title.clone())
            .unwrap_or_else(|| split_id.clone());
        let visible_indices: Vec<usize> = split_session
            .map(|s| {
                s.messages
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.role != cnx_runtime::Role::System)
                    .map(|(ix, _)| ix)
                    .collect()
            })
            .unwrap_or_default();
        let next_sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            split_id.hash(&mut h);
            if let Some(s) = split_session {
                s.messages.len().hash(&mut h);
                if let Some(last) = s.messages.last() {
                    last.id.hash(&mut h);
                    last.content.len().hash(&mut h);
                }
            }
            (h.finish(), visible_indices.len())
        };
        if self.aux_ui.split_thread_sig.get() != next_sig {
            self.aux_ui.split_thread_list.reset(visible_indices.len());
            self.aux_ui.split_thread_sig.set(next_sig);
        }
        let visible_indices = std::sync::Arc::new(visible_indices);
        let is_empty = visible_indices.is_empty();
        let is_running = self.active_runs.contains_key(&split_id);
        let focus_id = split_id.clone();
        let close_id = split_id.clone();
        let row_split_id = split_id;
        let app_entity = cx.entity();
        let colors_copy = *c;
        let text_size = self.ui_text(13.);

        div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .bg(rgb(c.root_bg))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgba(c.card_border))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(self.ui_text(13.))
                                    .font_medium()
                                    .truncate()
                                    .child(format!("{} · {title}", self.tr("分屏", "Split"))),
                            )
                            .when(is_running, |row| {
                                row.child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(6.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(11.))
                                        .text_color(rgb(c.link))
                                        .child(self.tr("运行中", "Running")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("split-focus-main")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("切到主视图", "Focus Main"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.activate_conversation(&focus_id, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("split-close-pane")
                                    .ghost()
                                    .xsmall()
                                    .child(Icon::new(Glyph::X).size(px(12.)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_split_pane_session(close_id.clone(), cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("split-pane-scroll")
                    .flex_1()
                    .min_h_0()
                    .v_flex()
                    .p_3()
                    .when(is_empty, |col| {
                        col.child(
                            div()
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(self.tr("该线程暂无消息", "No messages in this thread yet")),
                        )
                    })
                    .when(!is_empty, |col| {
                        col.child(
                            gpui::list(
                                self.aux_ui.split_thread_list.clone(),
                                move |ix, _window, cx| {
                                    let Some(&msg_idx) = visible_indices.get(ix) else {
                                        return div().into_any_element();
                                    };
                                    let app_ref = app_entity.read(cx);
                                    let Some(m) = app_ref
                                        .session_ref(&row_split_id)
                                        .and_then(|s| s.messages.get(msg_idx))
                                    else {
                                        return div().into_any_element();
                                    };
                                    let is_user = m.role == cnx_runtime::Role::User;
                                    let role_label = if is_user {
                                        "You"
                                    } else if m.role == cnx_runtime::Role::Assistant {
                                        "Assistant"
                                    } else {
                                        "Tool"
                                    };
                                    let preview = if m.content.trim().is_empty() {
                                        m.tool_result
                                            .as_ref()
                                            .map(|r| r.output.clone())
                                            .unwrap_or_default()
                                    } else {
                                        m.content.clone()
                                    };
                                    div()
                                        .pb_2()
                                        .child(
                                            div()
                                                .p(px(10.))
                                                .rounded(px(10.))
                                                .border_1()
                                                .border_color(rgba(colors_copy.card_border))
                                                .bg(if is_user {
                                                    rgba(colors_copy.card_user_bg)
                                                } else {
                                                    rgb(colors_copy.card_bg)
                                                })
                                                .v_flex()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_semibold()
                                                        .text_color(if is_user {
                                                            rgb(colors_copy.link)
                                                        } else {
                                                            rgba(colors_copy.foreground_subtle)
                                                        })
                                                        .child(role_label),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(text_size)
                                                        .line_height(px(20.))
                                                        .text_color(rgb(colors_copy.text_primary))
                                                        .child(preview),
                                                ),
                                        )
                                        .into_any_element()
                                },
                            )
                            .flex_1()
                            .size_full(),
                        )
                    }),
            )
            .child(
                div()
                    .p_3()
                    .border_t_1()
                    .border_color(rgba(c.card_border))
                    .h_flex()
                    .items_end()
                    .gap_2()
                    .child(
                        div().flex_1().child(
                            gpui_kit::component::input::Textarea::new(
                                &self.aux_ui.split_composer_input,
                            )
                            .min_h(px(40.))
                            .max_h(px(96.))
                            .rounded(px(10.)),
                        ),
                    )
                    .child(
                        Button::new("split-send-btn")
                            .primary()
                            .small()
                            .disabled(is_running)
                            .child(self.tr("发送", "Send"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_split_pane_prompt(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn export_turn_selective_share_bundle_action(
        &mut self,
        access_mode: cnx_app::github::ShareAccessMode,
        ttl_hours: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let mut selected: Vec<usize> = self
            .overlay_ui
            .share_selected_turns
            .iter()
            .copied()
            .collect();
        selected.sort_unstable();
        if self.session.messages.is_empty() {
            let msg = self
                .tr(
                    "当前会话暂无可导出的对话记录，请先切换到包含消息的会话后再导出分享包。",
                    "No messages in the active thread to export. Open a conversation with messages first.",
                )
                .to_string();
            self.overlay_ui.share_last_notice = msg.clone();
            self.aux_ui.export_notice = msg.clone();
            self.status_message = msg.clone();
            self.push_toast(
                crate::toast_stack::ToastKind::Warning,
                self.tr("无法导出空会话分享包", "Cannot export empty thread")
                    .to_string(),
                Some(msg),
                cx,
            );
            cx.notify();
            return;
        }
        let is_forkable = matches!(
            access_mode,
            cnx_app::github::ShareAccessMode::ForkAndContinue
        );
        self.status_message = if is_forkable {
            self.tr(
                "正在生成可复刻续聊分享包…",
                "Generating forkable redacted share bundle…",
            )
            .to_string()
        } else {
            self.tr("正在生成脱敏分享包…", "Generating redacted share bundle…")
                .to_string()
        };
        cx.notify();
        let session = self.session.clone();
        let custom_patterns = self.preferences.dlp_custom_patterns.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    cnx_app::github::guard_export_panic("share bundle", move || {
                        let report = cnx_app::github::build_turn_selective_share_bundle(
                            &session,
                            &selected,
                            access_mode,
                            ttl_hours,
                            &custom_patterns,
                        )
                        .map_err(|err| format!("{err:#}"))?;
                        let out_dir = cnx_app::desktop_state::state_root().join("shares");
                        std::fs::create_dir_all(&out_dir).map_err(|err| err.to_string())?;
                        let out_path = out_dir.join(format!("share-{}.json", report.share_id));
                        let html_path = out_dir.join(format!("share-{}.html", report.share_id));
                        std::fs::write(&out_path, &report.bundle_json)
                            .map_err(|err| err.to_string())?;
                        std::fs::write(&html_path, &report.standalone_html)
                            .map_err(|err| err.to_string())?;
                        Ok((report, out_path))
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok((report, out_path)) => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(report.bundle_json));
                        let bundle_label_zh = if is_forkable {
                            "可复刻续聊分享包"
                        } else {
                            "只读脱敏分享包"
                        };
                        let bundle_label_en = if is_forkable {
                            "forkable DLP share bundle"
                        } else {
                            "view-only DLP share bundle"
                        };
                        let notice = if this.language == Language::Chinese {
                            format!(
                                "已导出并复制{bundle_label_zh}（{} 轮对话，自动脱敏 {} 处敏感凭证）：{}",
                                report.turns_included,
                                report.dlp_redactions_applied,
                                out_path.display()
                            )
                        } else {
                            format!(
                                "Exported & copied {bundle_label_en} ({} turns, {} secrets redacted): {}",
                                report.turns_included,
                                report.dlp_redactions_applied,
                                out_path.display()
                            )
                        };
                        this.overlay_ui.share_last_notice = notice.clone();
                        this.aux_ui.export_notice = notice.clone();
                        this.status_message = notice.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Success,
                            if is_forkable {
                                this.tr("已导出可复刻续聊分享包", "Forkable share bundle exported")
                                    .to_string()
                            } else {
                                this.tr("已导出脱敏分享包", "Redacted share bundle exported")
                                    .to_string()
                            },
                            Some(notice),
                            cx,
                        );
                    }
                    Err(err) => {
                        this.overlay_ui.share_last_notice = err.clone();
                        this.aux_ui.export_notice = err.clone();
                        this.status_message = err.clone();
                        this.push_toast(
                            crate::toast_stack::ToastKind::Error,
                            this.tr("导出分享包失败", "Share bundle export failed")
                                .to_string(),
                            Some(err),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn import_shared_bundle_from_clipboard_action(&mut self, cx: &mut Context<Self>) {
        let Some(raw) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            self.status_message = self
                .tr(
                    "剪贴板中未找到分享包 JSON",
                    "No share bundle JSON in clipboard",
                )
                .into();
            cx.notify();
            return;
        };
        let res = cnx_app::github::guard_export_panic("import share bundle", || {
            cnx_app::github::import_shared_session_bundle(&raw, None)
                .map_err(|err| format!("{err:#}"))
        });
        match res {
            Ok(mut imported) => {
                imported.set_engine(self.preferences.engine);
                let sid = imported.id.clone();
                let title = imported.title.clone();
                self.session_summaries.insert(
                    sid.clone(),
                    desktop_state::SessionSummary::from_session(&imported),
                );
                self.session_history.insert(sid.clone(), imported.clone());
                self.conversations.insert(
                    0,
                    ConversationItem {
                        id: sid.clone(),
                        title,
                        is_active: true,
                    },
                );
                for c in &mut self.conversations {
                    c.is_active = c.id == sid;
                }
                self.session = imported;
                self.persist_active_session();
                self.status_message = if self.language == Language::Chinese {
                    "已成功导入并分叉分享会话包".into()
                } else {
                    "Imported shared session bundle".into()
                };
            }
            Err(err) => {
                self.status_message = if self.language == Language::Chinese {
                    format!("导入分享包失败：{err}")
                } else {
                    format!("Share import failed: {err}")
                };
                self.push_toast(
                    crate::toast_stack::ToastKind::Error,
                    self.tr("导入分享包失败", "Share import failed").to_string(),
                    Some(err),
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub(crate) fn stage_sanitized_static_preview_site_action(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace_dir.clone();
        let stage_root = cnx_app::desktop_state::state_root()
            .join("staged-sites")
            .join(cnx_app::desktop_state::new_id());
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    cnx_app::github::guard_export_panic("stage preview site", move || {
                        cnx_app::github::stage_static_preview_site(&ws, &stage_root)
                            .map_err(|err| format!("{err:#}"))
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(report) => {
                        let index_candidate = report.staging_dir.join(&report.entry_html_rel);
                        if index_candidate.is_file() {
                            let _ = crate::open_external::launch_in_default_browser(
                                index_candidate.as_os_str(),
                            );
                        }
                        this.status_message = if this.language == Language::Chinese {
                            format!(
                                "已生成零密钥静态预览包（{} 个文件，拦截 {} 个敏感文件）：{}",
                                report.files_copied,
                                report.skipped_sensitive_files.len(),
                                report.staging_dir.display()
                            )
                        } else {
                            format!(
                                "Staged sanitized preview site ({} files, {} sensitive skipped): {}",
                                report.files_copied,
                                report.skipped_sensitive_files.len(),
                                report.staging_dir.display()
                            )
                        };
                    }
                    Err(err) => {
                        this.status_message = if this.language == Language::Chinese {
                            format!("生成静态预览站点失败：{err}")
                        } else {
                            format!("Failed staging preview site: {err}")
                        };
                        this.push_toast(
                            crate::toast_stack::ToastKind::Error,
                            this.tr("生成静态预览失败", "Static preview staging failed")
                                .to_string(),
                            Some(err),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
