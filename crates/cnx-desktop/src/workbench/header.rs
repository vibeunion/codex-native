use super::*;

impl PiDesktopApp {
    pub(super) fn header(
        &self,
        compact: bool,
        viewport_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = if self.settings_ui.show_settings {
            self.t().settings.into()
        } else {
            match self.sidebar.selected_nav {
                "skills" => self.t().skills_tools.into(),
                "automations" => self.t().automations.into(),
                _ => self.session.title.clone(),
            }
        };
        let sidebar_open = self.sidebar.sidebar_visible && !self.settings_ui.show_settings;
        let side_pane_shares_row = (self.review_ui.review_visible || self.workflow_pane_active())
            && !crate::ui_primitives::review_uses_single_column(viewport_width);
        let header_width =
            chat_content_width(viewport_width, sidebar_open, side_pane_shares_row, false);
        let chrome = header_chrome(header_width, compact);
        div()
            .h(WORKBENCH_HEADER_HEIGHT)
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .gap_2()
            .px_3()
            .when(!self.session.messages.is_empty(), |row| {
                row.border_b_1().border_color(rgba(c.card_border))
            })
            .when(compact || !self.sidebar.sidebar_visible, |row| {
                row.pl(px(if cfg!(target_os = "macos") { 96. } else { 16. }))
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
                    .on_click(cx.listener(|this, _, window, cx| this.new_conversation(window, cx))),
                )
            })
            .when(compact, |row| {
                row.children([
                    icon_button("compact-new", self.t().new_conversation, Glyph::SquarePen)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.new_conversation(window, cx)),
                        ),
                    icon_button(
                        "compact-history",
                        self.t().conversation_history,
                        Glyph::MessagesSquare,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar.selected_nav = "history";
                        this.settings_ui.show_settings = false;
                        cx.notify();
                    })),
                    icon_button("compact-skills", self.t().skills_tools, Glyph::Sparkles).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.sidebar.selected_nav = "skills";
                            this.settings_ui.show_settings = false;
                            cx.notify();
                        }),
                    ),
                    icon_button("compact-auto", self.t().automations, Glyph::CalendarClock)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar.selected_nav = "automations";
                            this.settings_ui.show_settings = false;
                            cx.notify();
                        })),
                    icon_button("compact-settings", self.t().settings, Glyph::Settings).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.settings_ui.show_settings = !this.settings_ui.show_settings;
                            cx.notify();
                        }),
                    ),
                ])
            })
            .child(
                header_title_cluster()
                    .when(
                        !self.settings_ui.show_settings && !self.session.messages.is_empty(),
                        |title_row| {
                            let header_ws = self
                                .session
                                .cwd
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(PathBuf::from)
                                .unwrap_or_else(|| self.active_workspace_dir());
                            let header_ws_full = header_ws.display().to_string();
                            let header_ws_short = compact_display_path(&header_ws);
                            let header_branch = self
                                .session
                                .worktree_branch
                                .is_none()
                                .then(|| self.session.git_branch.clone())
                                .flatten()
                                .filter(|b| !b.trim().is_empty());
                            let header_model = self
                                .session
                                .model
                                .clone()
                                .filter(|m| !m.trim().is_empty());
                            title_row
                                .child(
                                    Button::new("header-workspace-folder")
                                        .ghost()
                                        .small()
                                        .h(px(28.))
                                        .w(px(28.))
                                        .rounded(px(8.))
                                        .icon(Glyph::Folder)
                                        .tooltip(header_ws_full.clone())
                                        .accessibility_label(self.workspace_name()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex_shrink(1.)
                                        .truncate()
                                        .text_size(self.ui_text(14.))
                                        .font_semibold()
                                        .text_color(rgb(c.text_primary))
                                        .child(title),
                                )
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
                                .when(chrome.context_pills, |row| {
                                    row.child(
                                        header_context_pill_row()
                                            .child(
                                                div()
                                                    .id("header-workspace-path-pill")
                                                    .flex_shrink_0()
                                                    .max_w(px(180.))
                                                    .px(px(7.))
                                                    .py(px(2.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgba(c.card_border))
                                                    .bg(rgba(c.card_user_bg))
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .whitespace_nowrap()
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .tooltip(move |window, cx| {
                                                        gpui_kit::component::tooltip::Tooltip::new(
                                                            header_ws_full.clone(),
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .child(header_ws_short),
                                            ),
                                    )
                                })
                                .when_some(header_branch.filter(|_| chrome.context_pills), |row, branch| {
                                    row.child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .max_w(px(140.))
                                            .px(px(7.))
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
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(branch),
                                            ),
                                    )
                                })
                                .when_some(header_model.filter(|_| chrome.context_pills), |row, model| {
                                    row.child(
                                        div()
                                            .max_w(px(130.))
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .bg(rgba(c.card_user_bg))
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(model),
                                    )
                                })
                                .when_some(
                                    self.session
                                        .worktree_branch
                                        .clone()
                                        .filter(|_| chrome.context_pills),
                                    |row, wt_branch| {
                                        let busy = self.is_executing;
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
                                                    div()
                                                        .max_w(px(140.))
                                                        .truncate()
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(wt_branch),
                                                )
                                                .child({
                                                    let app = cx.entity().downgrade();
                                                    let is_zh = self.language == Language::Chinese;
                                                    Button::new("worktree-apply-btn")
                                                        .ghost()
                                                        .small()
                                                        .h(px(20.))
                                                        .px(px(6.))
                                                        .tooltip(self.tr(
                                                            "合并 / 应用 Worktree 修改回原分支",
                                                            "Apply or Merge worktree changes to base branch",
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .child(self.tr("应用 / 合并", "Merge ▾")),
                                                        )
                                                        .dropdown_menu_with_anchor(
                                                            Anchor::BottomLeft,
                                                            move |menu, _, _| {
                                                                let strategies = [
                                                                    (
                                                                        cnx_runtime::worktree::WorktreeMergeStrategy::ApplyPatch,
                                                                        if is_zh { "补丁应用 (保留工作区未提交)" } else { "Apply Patch" },
                                                                    ),
                                                                    (
                                                                        cnx_runtime::worktree::WorktreeMergeStrategy::SquashCommit,
                                                                        if is_zh { "Squash 合并为单次提交" } else { "Squash & Commit" },
                                                                    ),
                                                                    (
                                                                        cnx_runtime::worktree::WorktreeMergeStrategy::MergeCommit,
                                                                        if is_zh { "Merge Commit 保留分支历史" } else { "Merge Commit (--no-ff)" },
                                                                    ),
                                                                ];
                                                                let mut m = menu;
                                                                for (strategy, label) in strategies {
                                                                    let app = app.clone();
                                                                    m = m.item(PopupMenuItem::new(label).on_click(
                                                                        move |_, _, cx| {
                                                                            let _ = app.update(cx, |this, cx| {
                                                                                this.merge_active_worktree(strategy, cx);
                                                                            });
                                                                        },
                                                                    ));
                                                                }
                                                                m
                                                            },
                                                        )
                                                })
                                                .child(
                                                    Button::new("worktree-diff-btn")
                                                        .ghost()
                                                        .small()
                                                        .h(px(20.))
                                                        .px(px(6.))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .child(self.tr("差异", "Diff")),
                                                        )
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                if !this.review_ui.review_visible {
                                                                    this.toggle_review(window, cx);
                                                                } else {
                                                                    this.refresh_review(cx);
                                                                }
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("worktree-clean-btn")
                                                        .ghost()
                                                        .small()
                                                        .h(px(20.))
                                                        .px(px(6.))
                                                        .disabled(busy)
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .child(self.tr("清理", "Clean")),
                                                        )
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.cleanup_active_worktree(cx);
                                                        })),
                                                ),
                                        )
                                    },
                                )
                                .when(
                                    chrome.context_pills
                                        && self.session.worktree_branch.is_none()
                                        && !self.review.files.is_empty(),
                                    |row| {
                                        let busy = self.is_executing || self.ws_ops.worktree_loading;
                                        row.child(
                                            Button::new("header-handoff-worktree-btn")
                                                .ghost()
                                                .xsmall()
                                                .h(px(22.))
                                                .px(px(8.))
                                                .disabled(busy)
                                                .tooltip(self.tr(
                                                    "将当前未提交改动（含未跟踪文件）安全移交给隔离 Worktree（主目录保留 stash 备份）",
                                                    "Move local uncommitted changes into an isolated Worktree (stash backup kept)",
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(c.link))
                                                        .child(self.tr("→ Worktree 移交", "→ Worktree")),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.handoff_active_session_to_worktree(true, cx);
                                                })),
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
                                        let tooltip = self
                                            .session
                                            .remote_sandbox_endpoint
                                            .clone()
                                            .unwrap_or_else(|| {
                                                self.preferences.remote_sandbox.endpoint_url.clone()
                                            });
                                        row.child(
                                            div()
                                                .id("header-remote-pill")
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
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(c.accent_green))
                                                        .child(format!("Remote: {short_id} ({tooltip})")),
                                                ),
                                        )
                                    },
                                )
                                .when(
                                    chrome.context_pills
                                        && self.session.remote_sandbox_id.is_none()
                                        && self.preferences.direct_remote.enabled
                                        && !self.preferences.direct_remote.target.trim().is_empty(),
                                    |row| {
                                        let label = format!(
                                            "{}: {}",
                                            self.preferences.direct_remote.mode.label(),
                                            self.preferences.direct_remote.target.trim()
                                        );
                                        row.child(
                                            div()
                                                .id("header-direct-remote-pill")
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
                                                        .child(label),
                                                ),
                                        )
                                    },
                                )
                                .when_some(
                                    self.sync_remote
                                        .update_info
                                        .as_ref()
                                        .filter(|u| u.has_update && chrome.context_pills)
                                        .cloned(),
                                    |row, upd| {
                                        row.child(
                                            Button::new("header-update-pill")
                                                .ghost()
                                                .xsmall()
                                                .h(px(22.))
                                                .px(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(c.accent_green))
                                                        .child(format!("↑ {}", upd.latest_version)),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.settings_ui.show_settings = true;
                                                    this.settings_ui.settings_section =
                                                        SettingsSection::General;
                                                    cx.notify();
                                                })),
                                        )
                                    },
                                )
                                .when(chrome.context_pills, |row| {
                                    row.child(
                                    Button::new("header-quick-ask-btn")
                                        .ghost()
                                        .xsmall()
                                        .h(px(22.))
                                        .px(px(8.))
                                        .tooltip("Quick Ask Launcher (⌘⇧Space)")
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .child("Quick Ask"),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let app_weak = cx.entity().downgrade();
                                            let lang = this.language;
                                            crate::popout_window::open_quick_ask_window(app_weak, lang, cx);
                                        })),
                                    )
                                })
                                .when(chrome.context_pills && !self.project_overrides.pinned_files.is_empty(), |row| {
                                    let pin_n = self.project_overrides.pinned_files.len();
                                    row.child(
                                        Button::new("header-pinned-pill")
                                            .ghost()
                                            .xsmall()
                                            .h(px(22.))
                                            .px(px(8.))
                                            .tooltip(self.project_overrides.pinned_files.join(", "))
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(rgb(c.link))
                                                    .child(format!("Pin: {pin_n}")),
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.overlay_ui.right_panel_tab = RightPanelTab::Files;
                                                if !this.review_ui.review_visible {
                                                    this.toggle_review(window, cx);
                                                } else {
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                })
                                .when(chrome.context_pills && !self.active_runs.is_empty(), |row| {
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
                                                this.sidebar.sidebar_status_filter = if app_n > 0 {
                                                    SidebarStatusFilter::NeedsApproval
                                                } else {
                                                    SidebarStatusFilter::Running
                                                };
                                                cx.notify();
                                            })),
                                    )
                                })
                        },
                    ),
            )
            .child(icon_button(
                "header-help",
                self.tr("帮助", "Help"),
                Glyph::CircleQuestionMark,
            ))
            .when(!self.session.messages.is_empty(), |row| {
                row.child(
                    icon_button(
                        "find-in-thread-btn",
                        self.tr("在当前会话中查找 (⌘F)", "Find in thread"),
                        Glyph::Search,
                    )
                    .selected(self.aux_ui.thread_find_open)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_thread_find(window, cx);
                    })),
                )
                .child(
                    Button::new("thread-outline-btn")
                        .ghost()
                        .xsmall()
                        .selected(self.aux_ui.thread_outline_open)
                        .tooltip(self.tr("打开长会话回合目录", "Toggle conversation turn outline"))
                        .child(self.tr("目录", "Outline"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.aux_ui.thread_outline_open = !this.aux_ui.thread_outline_open;
                            cx.notify();
                        })),
                )
                .child({
                    let has_note = self
                        .preferences
                        .thread_notes
                        .get(&self.session.id)
                        .is_some_and(|n| !n.trim().is_empty());
                    Button::new("thread-notes-btn")
                        .ghost()
                        .xsmall()
                        .selected(self.aux_ui.thread_notes_open || has_note)
                        .tooltip(self.tr("线程持久化 Markdown 便签", "Toggle thread Markdown scratchpad"))
                        .child(if has_note {
                            self.tr("便签●", "Notes●")
                        } else {
                            self.tr("便签", "Notes")
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_thread_notes_action(window, cx);
                        }))
                })
                .when(chrome.secondary_actions, |row| {
                    row.child(
                    Button::new("thread-tools-expand-all")
                        .ghost()
                        .xsmall()
                        .tooltip(self.tr("展开当前会话全部工具输出与推理", "Expand all tools in thread"))
                        .child(self.tr("全展", "Expand"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.expand_all_thread_tools_action(cx);
                        })),
                    )
                })
                .when(chrome.secondary_actions, |row| {
                    row.child(
                    Button::new("thread-tools-collapse-all")
                        .ghost()
                        .xsmall()
                        .tooltip(self.tr("收起当前会话全部工具输出与推理", "Collapse all tools in thread"))
                        .child(self.tr("全收", "Collapse"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.collapse_all_thread_tools_action(cx);
                        })),
                    )
                })
                .child(
                    Button::new("thread-tools-err-filter")
                        .ghost()
                        .xsmall()
                        .selected(self.aux_ui.tool_errors_only_filter)
                        .tooltip(self.tr("仅显示失败的工具调用", "Show only failed tool calls"))
                        .child(self.tr("仅报错", "Errors Only"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_tool_errors_only_action(cx);
                        })),
                )
                .child(
                    Button::new("thread-view-filter-btn")
                        .ghost()
                        .xsmall()
                        .selected(self.transcript_ui.thread_view_filter != ThreadViewFilter::All)
                        .tooltip(self.tr("切换会话消息过滤 (全部/已固定/含代码块)", "Cycle thread view filter (All / Pinned / Code)"))
                        .child(match self.transcript_ui.thread_view_filter {
                            ThreadViewFilter::All => self.tr("视图:全部", "View:All"),
                            ThreadViewFilter::PinnedOnly => self.tr("仅已固定", "Pinned"),
                            ThreadViewFilter::CodeOnly => self.tr("仅代码", "Code Only"),
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cycle_thread_view_filter_action(cx);
                        })),
                )
                .when(chrome.secondary_actions, |row| {
                    row.child(
                    Button::new("thread-auto-title-btn")
                        .ghost()
                        .xsmall()
                        .tooltip(self.tr("根据首条消息本地智能生成标题 (0 Token)", "Auto-generate concise title locally (0 tokens)"))
                        .child(self.tr("智能标题", "Auto-Title"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.auto_title_active_session_action(cx);
                        })),
                    )
                })
                .child(
                    Button::new("header-activity-center-btn")
                        .ghost()
                        .xsmall()
                        .selected(self.activity.activity_drawer_open)
                        .tooltip(self.tr("全局事件与任务动态中心", "Activity & Notification Center"))
                        .child(if self.activity.activity_unread > 0 {
                            format!(
                                "{} ({})",
                                self.tr("动态", "Activity"),
                                self.activity.activity_unread
                            )
                        } else {
                            self.tr("动态", "Activity").to_string()
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_activity_drawer_action(cx);
                        })),
                )
                .child({
                    let is_split = self.aux_ui.split_session_id.is_some();
                    icon_button(
                        "split-pane-toggle",
                        self.tr("双线程分屏", "Toggle Split-Pane Thread"),
                        Glyph::PanelRightOpen,
                    )
                    .selected(is_split)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let target = this
                            .aux_ui.split_session_id
                            .clone()
                            .unwrap_or_else(|| this.session.id.clone());
                        this.toggle_split_pane_session(target, cx);
                    }))
                })
                .child(
                    Button::new("handoff-cli-thread")
                        .ghost()
                        .xsmall()
                        .tooltip(if self.codex_eco.cli_handoff_notice.is_empty() {
                            self.tr("复制 cnx-cli resume 命令在终端继续", "Handoff & resume this session in cnx-cli").to_string()
                        } else {
                            self.codex_eco.cli_handoff_notice.clone()
                        })
                        .child("CLI")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.handoff_session_to_cli_action(cx);
                        })),
                )
                .when(chrome.secondary_actions, |row| {
                    let any_expanded = self.session.messages.iter().any(|m| {
                        m.tool_result
                            .as_ref()
                            .is_some_and(|tr| self.transcript_ui.expanded_tools.contains(&tr.tool_call_id))
                            || m.tool_calls.as_ref().is_some_and(|calls| {
                                calls.iter().any(|tc| self.transcript_ui.expanded_tools.contains(&tc.id))
                            })
                    });
                    row.child(
                        Button::new("toggle-all-tools-btn")
                            .ghost()
                            .xsmall()
                            .tooltip(self.tr(
                                "一键展开或折叠所有工具卡片",
                                "Expand or collapse all tool cards in this thread",
                            ))
                            .child(if any_expanded {
                                self.tr("折叠工具", "Collapse Tools")
                            } else {
                                self.tr("展开工具", "Expand Tools")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_all_tools_expanded(!any_expanded, cx);
                            })),
                    )
                })
                .child(
                    Button::new("export-html-btn")
                        .ghost()
                        .xsmall()
                        .tooltip(self.tr("导出独立 HTML 会话报告", "Export self-contained HTML transcript"))
                        .child("HTML")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.export_active_session_html(cx);
                        })),
                )
                .child(
                    icon_button(
                        "popout-thread",
                        self.tr("弹出实时独立窗口", "Pop out live conversation"),
                        Glyph::ExternalLink,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.popout_session_live(this.session.id.clone(), cx);
                    })),
                )
            })
            .child({
                let is_zh = self.language == Language::Chinese;
                let app = cx.entity().downgrade();
                Button::new("export-session-menu")
                    .ghost()
                    .small()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .tooltip(if self.aux_ui.export_notice.is_empty() {
                        self.tr("导出会话 / 分享 Gist", "Export Session / Share GitHub Gist")
                            .to_string()
                    } else {
                        self.aux_ui.export_notice.clone()
                    })
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(Icon::new(Glyph::Share2).size(px(14.)))
                            .when(!self.aux_ui.export_notice.is_empty(), |row| {
                                row.child(
                                    div()
                                        .w(px(6.))
                                        .h(px(6.))
                                        .rounded_full()
                                        .bg(rgb(c.accent_green)),
                                )
                            }),
                    )
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                        let app_md = app.clone();
                        let app_js = app.clone();
                        let app_html = app.clone();
                        let app_gist = app.clone();
                        let md_lbl = if is_zh { "导出 Markdown (.md)" } else { "Export Markdown (.md)" };
                        let js_lbl = if is_zh { "导出 JSON (.json)" } else { "Export JSON (.json)" };
                        let html_lbl = if is_zh { "导出独立 HTML (.html)" } else { "Export HTML (.html)" };
                        let gist_lbl = if is_zh { "创建 GitHub Gist" } else { "Share as GitHub Gist" };
                        menu.item(PopupMenuItem::new(md_lbl).on_click(move |_, _, cx| {
                            let _ = app_md.update(cx, |this, cx| this.export_active_session_markdown(cx));
                        }))
                        .item(PopupMenuItem::new(js_lbl).on_click(move |_, _, cx| {
                            let _ = app_js.update(cx, |this, cx| this.export_active_session_json(cx));
                        }))
                        .item(PopupMenuItem::new(html_lbl).on_click(move |_, _, cx| {
                            let _ = app_html.update(cx, |this, cx| this.export_active_session_html(cx));
                        }))
                        .item(PopupMenuItem::new(gist_lbl).on_click(move |_, _, cx| {
                            let _ = app_gist.update(cx, |this, cx| this.share_active_session_gist(cx));
                        }))
                    })
            })
            .child({
                let is_zh = self.language == Language::Chinese;
                let targets = crate::open_external::cached_available_targets();
                let app = cx.entity().downgrade();
                Button::new("open-external-menu")
                    .ghost()
                    .small()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .tooltip(self.tr("在外部 IDE / 访达中打开", "Open in IDE / Finder"))
                    .accessibility_label(self.tr("打开方式", "Open in"))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(self.ui_text(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(Icon::new(Glyph::Folder).size(px(14.)))
                            .child(self.tr("打开", "Open"))
                            .child(Icon::new(Glyph::ChevronDown).size(px(12.))),
                    )
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                        for target in &targets {
                            let target = *target;
                            let app = app.clone();
                            menu = menu.item(
                                PopupMenuItem::new(target.label(is_zh)).on_click(
                                    move |_, _, cx| {
                                        let _ = app.update(cx, |this, cx| {
                                            let path = this.active_workspace_dir();
                                            if let Err(err) =
                                                crate::open_external::open_workspace_in(
                                                    target, &path,
                                                )
                                            {
                                                this.run_error = Some(err.to_string());
                                                cx.notify();
                                            }
                                        });
                                    },
                                ),
                            );
                        }
                        menu
                    })
            })
            .child(
                icon_button(
                    "toggle-side-chat",
                    self.tr("临时侧边问答 (/side)", "Toggle Side-Chat (/side)"),
                    Glyph::MessageSquare,
                )
                .selected(self.aux_ui.side_chat_open)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_side_chat(window, cx))),
            )
            .child(
                icon_button(
                    "toggle-terminal",
                    self.tr("终端", "Toggle terminal"),
                    Glyph::Terminal,
                )
                .selected(self.terminal_ui.terminal_visible)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_terminal(cx))),
            )
            .child(
                icon_button(
                    "toggle-review",
                    if self.workflow_pane_active() {
                        self.tr("收起工作流侧栏", "Close workflow side pane")
                    } else {
                        self.tr("变更审查", "Toggle side panel")
                    },
                    if self.review_ui.review_visible || self.workflow_pane_active() {
                        Glyph::PanelRightClose
                    } else {
                        Glyph::PanelRightOpen
                    },
                )
                .selected(self.review_ui.review_visible || self.workflow_pane_active())
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.workflow_pane_active() {
                        this.close_workflow_pane(window, cx);
                    } else {
                        this.toggle_review(window, cx);
                    }
                })),
            )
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
            )
            .into_any_element()
    }
    pub(super) fn side_chat_drawer(&self, c: &ThemeColors, cx: &mut Context<Self>) -> AnyElement {
        div()
            .w(px(340.))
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
                                    .child(self.tr("临时侧边问答 (Side-Chat)", "Ephemeral Side-Chat")),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap(px(4.))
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
}
