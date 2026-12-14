use super::*;

impl PiDesktopApp {
    pub(super) fn sidebar_projects_and_tasks_list(
        &self,
        visible_conversations: &[&ConversationItem],
        archived_count: usize,
        query: &str,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut root = div().v_flex().flex_1().min_h_0();
        root = root
            .child(
                div()
                    .id("sidebar-projects-scroll")
                    .flex_shrink_0()
                    .max_h(px(280.))
                    .overflow_y_scroll()
                    .v_flex()
                    .gap_1()
                    .px_2()
                    .child(
                            div()
                                .pt(px(16.))
                                .px_2()
                                .h(px(28.))
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr("项目", "Projects")),
                                )
                                .child({
                                    let all_collapsed = self.are_all_projects_collapsed();
                                    let has_groups =
                                        !self.project_nav.project_tree_groups.is_empty();
                                    let collapse_all_lbl = if all_collapsed {
                                        self.tr("展开全部项目", "Expand all projects")
                                    } else {
                                        self.tr("折叠全部项目", "Collapse all projects")
                                    };
                                    let app_add = cx.entity().downgrade();
                                    let open_folder_lbl =
                                        self.tr("打开本地文件夹...", "Open Local Folder...");
                                    let clone_gh_lbl =
                                        self.tr("从 GitHub 克隆...", "Clone from GitHub...");
                                    let import_codex_lbl =
                                        self.tr("从 Codex 导入...", "Import from Codex...");
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .when(has_groups, |row| {
                                            row.child(
                                                Button::new("toggle-collapse-all-projects")
                                                    .ghost()
                                                    .small()
                                                    .w(px(22.))
                                                    .h(px(22.))
                                                    .p_0()
                                                    .flex_shrink_0()
                                                    .icon(if all_collapsed {
                                                        Glyph::ChevronRight
                                                    } else {
                                                        Glyph::ChevronDown
                                                    })
                                                    .tooltip(collapse_all_lbl)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_collapse_all_projects(cx);
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new("new-project")
                                                .ghost()
                                                .small()
                                                .w(px(24.))
                                                .h(px(24.))
                                                .p_0()
                                                .flex_shrink_0()
                                                .icon(Glyph::Plus)
                                                .tooltip(self.tr("添加项目", "Add Project"))
                                                .disabled(self.project_nav.project_selecting)
                                                .dropdown_menu_with_anchor(
                                                    Anchor::BottomRight,
                                                    move |menu, _, _| {
                                                        let app1 = app_add.clone();
                                                        let app2 = app_add.clone();
                                                        let app3 = app_add.clone();
                                                        let app4 = app_add.clone();
                                                        let menu = menu
                                                            .item(
                                                                PopupMenuItem::new(open_folder_lbl)
                                                                    .on_click(
                                                                        move |_, window, cx| {
                                                                            let _ = app1.update(
                                                                                cx,
                                                                                |this, cx| {
                                                                                    this.select_project(
                                                                                        None, window, cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        },
                                                                    ),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(clone_gh_lbl)
                                                                    .on_click(
                                                                        move |_, window, cx| {
                                                                            let _ = app2.update(
                                                                                cx,
                                                                                |this, cx| {
                                                                                    this.open_clone_repo_modal(
                                                                                        None, window, cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        },
                                                                    ),
                                                            )
                                                            .item(
                                                                PopupMenuItem::new(
                                                                    import_codex_lbl,
                                                                )
                                                                .on_click(
                                                                    move |_, window, cx| {
                                                                        let _ = app3.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.open_codex_import_wizard(
                                                                                    window, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                    },
                                                                ),
                                                            );
                                                        if has_groups {
                                                            menu.item(
                                                                PopupMenuItem::new(
                                                                    collapse_all_lbl,
                                                                )
                                                                .on_click(move |_, _, cx| {
                                                                    let _ = app4.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.toggle_collapse_all_projects(
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }),
                                                            )
                                                        } else {
                                                            menu
                                                        }
                                                    },
                                                ),
                                        )
                                }),
                        )
                        .when(
                            self.project_nav.project_tree_groups.is_empty() && !visible_conversations.is_empty(),
                            |list| {
                                list.child(
                                    Button::new("sidebar-workspace")
                                        .ghost()
                                        .small()
                                        .h(SIDEBAR_NAV_ROW_HEIGHT)
                                        .rounded(SIDEBAR_NAV_RADIUS)
                                        .justify_start()
                                        .px(px(8.))
                                        .w_full()
                                        .disabled(self.project_nav.project_selecting)
                                        .tooltip(self.workspace_dir.display().to_string())
                                        .accessibility_label(self.workspace_name())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.select_project(None, window, cx);
                                        }))
                                        .child(
                                            div()
                                                .w_full()
                                                .h_flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    Icon::new(Glyph::Folder)
                                                        .size(px(16.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .flex_shrink_0(),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(14.))
                                                        .child(self.workspace_name()),
                                                ),
                                        ),
                                )
                            },
                        )
                        .children(self.project_nav.project_tree_groups.iter().map(|group| {
                            let is_collapsed = self.project_nav.collapsed_projects.contains(&group.root);
                            let active_group = group.root == self.workspace_dir;
                            let root_for_toggle = group.root.clone();
                            let root_for_new = group.root.clone();
                            let root_for_wt = group.root.clone();
                            let running_count = group.threads.iter().filter(|t| t.running).count();
                            let other_threads: Vec<_> = if !active_group && !is_collapsed {
                                group
                                    .threads
                                    .iter()
                                    .filter(|t| {
                                        !t.archived
                                            && (query.is_empty()
                                                || contains_ignore_case(&t.title, query))
                                    })
                                    .take(12)
                                    .collect()
                            } else {
                                Vec::new()
                            };
                            let app = cx.entity().downgrade();
                            let new_thread_lbl = self.tr("新建线程", "New Thread");
                            let new_wt_lbl =
                                self.tr("新建 Worktree 隔离线程", "New Worktree Thread");
                            let remote_enabled = self.remote_sandbox_plugin_enabled();
                            let new_remote_lbl =
                                self.tr("新建远程容器线程", "New Remote Sandbox Thread");
                            div()
                                .id(format!("proj-group-{}", group.root.to_string_lossy()))
                                .v_flex()
                                .w_full()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .w_full()
                                        .child(
                                            Button::new(format!(
                                                "proj-hdr-{}",
                                                group.root.to_string_lossy()
                                            ))
                                            .ghost()
                                            .small()
                                            .h_auto()
                                            .py(px(4.))
                                            .rounded(SIDEBAR_NAV_RADIUS)
                                            .justify_start()
                                            .px(px(6.))
                                            .selected(active_group)
                                            .flex_1()
                                            .min_w_0()
                                            .tooltip(group.root.display().to_string())
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .child(
                                                        Icon::new(if is_collapsed {
                                                            Glyph::ChevronRight
                                                        } else {
                                                            Glyph::ChevronDown
                                                        })
                                                        .size(px(12.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .flex_shrink_0(),
                                                    )
                                                    .child(
                                                        Icon::new(Glyph::Folder)
                                                            .size(px(14.))
                                                            .text_color(if active_group {
                                                                gpui::Hsla::from(rgb(c.link))
                                                            } else {
                                                                gpui::Hsla::from(rgba(
                                                                    c.foreground_subtle,
                                                                ))
                                                            })
                                                            .flex_shrink_0(),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .flex_1()
                                                            .v_flex()
                                                            .gap(px(1.))
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(px(13.))
                                                                    .when(active_group, |d| {
                                                                        d.font_semibold()
                                                                    })
                                                                    .child(group.name.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(px(10.5))
                                                                    .text_color(rgba(
                                                                        c.foreground_subtlest,
                                                                    ))
                                                                    .child(compact_display_path(
                                                                        &group.root,
                                                                    )),
                                                            ),
                                                    )
                                                    .when(!group.exists_on_disk, |row| {
                                                        row.child(
                                                            div()
                                                                .px(px(4.))
                                                                .py(px(1.))
                                                                .rounded(px(4.))
                                                                .bg(rgba(c.card_user_bg))
                                                                .text_size(px(9.5))
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                ))
                                                                .child(self.tr("离线", "Offline")),
                                                        )
                                                    })
                                                    .when(running_count > 0, |row| {
                                                        row.child(
                                                            div()
                                                                .px(px(5.))
                                                                .py(px(1.))
                                                                .rounded_full()
                                                                .bg(rgba(c.card_user_bg))
                                                                .text_size(px(10.))
                                                                .text_color(rgb(c.accent_green))
                                                                .child(format!("{running_count}")),
                                                        )
                                                    }),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_project_collapse(
                                                    root_for_toggle.clone(),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            Button::new(format!(
                                                "proj-add-{}",
                                                group.root.to_string_lossy()
                                            ))
                                            .ghost()
                                            .small()
                                            .w(px(24.))
                                            .h(px(24.))
                                            .p_0()
                                            .flex_shrink_0()
                                            .icon(Glyph::Plus)
                                            .tooltip(new_thread_lbl)
                                            .dropdown_menu_with_anchor(
                                                Anchor::BottomRight,
                                                move |menu, _, _| {
                                                    let app1 = app.clone();
                                                    let app2 = app.clone();
                                                    let app3 = app.clone();
                                                    let r1 = root_for_new.clone();
                                                    let r2 = root_for_wt.clone();
                                                    let r3 = root_for_wt.clone();
                                                    let menu = menu
                                                        .item(
                                                            PopupMenuItem::new(new_thread_lbl)
                                                                .on_click(move |_, _, cx| {
                                                                    let _ = app1.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.open_project_thread(
                                                                                r1.clone(),
                                                                                None,
                                                                                true,
                                                                                false,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }),
                                                        )
                                                        .item(
                                                            PopupMenuItem::new(new_wt_lbl)
                                                                .on_click(move |_, _, cx| {
                                                                    let _ = app2.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.open_project_thread(
                                                                                r2.clone(),
                                                                                None,
                                                                                false,
                                                                                true,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }),
                                                        );
                                                    if remote_enabled {
                                                        menu.item(
                                                            PopupMenuItem::new(new_remote_lbl)
                                                                .on_click(move |_, window, cx| {
                                                                    let _ = app3.update(cx, |_this, cx| {
                                                                        let dir = r3.clone();
                                                                        let worker = cx
                                                                            .background_executor()
                                                                            .spawn(async move {
                                                                                let mut cmd = std::process::Command::new("git");
                                                                                cmd.args(["remote", "get-url", "origin"])
                                                                                    .current_dir(&dir);
                                                                                crate::file_browser::run_std_command_bounded(
                                                                                    &mut cmd,
                                                                                    "git remote get-url",
                                                                                    std::time::Duration::from_secs(5),
                                                                                    16 * 1024,
                                                                                )
                                                                                .ok()
                                                                                .filter(|o| o.status.success())
                                                                                .map(|o| {
                                                                                    String::from_utf8_lossy(&o.stdout)
                                                                                        .trim()
                                                                                        .to_string()
                                                                                })
                                                                                .filter(|s| !s.is_empty())
                                                                            });
                                                                        cx.spawn_in(
                                                                            window,
                                                                            async move |this, cx| {
                                                                                let repo_url =
                                                                                    worker.await;
                                                                                let _ = this
                                                                                    .update_in(
                                                                                        cx,
                                                                                        |this,
                                                                                         window,
                                                                                         cx| {
                                                                                            this.new_remote_sandbox_conversation(
                                                                                                repo_url,
                                                                                                window,
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                            },
                                                                        )
                                                                        .detach();
                                                                    });
                                                                }),
                                                        )
                                                    } else {
                                                        menu
                                                    }
                                                },
                                            ),
                                        ),
                                )
                                .when(!other_threads.is_empty(), |col| {
                                    col.child(div().v_flex().pl(px(14.)).gap(px(1.)).children(
                                        other_threads.into_iter().map(|thread| {
                                            let r = group.root.clone();
                                            let tid = thread.id.clone();
                                            let pop_tid = thread.id.clone();
                                            let pop_lbl = self.tr("独立窗口监控", "Pop out live window");
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(2.))
                                                .w_full()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .child(
                                                            Button::new(format!(
                                                                "proj-thread-{}-{}",
                                                                group.root.to_string_lossy(),
                                                                thread.id
                                                            ))
                                                            .ghost()
                                                            .small()
                                                            .h(px(26.))
                                                            .rounded(SIDEBAR_NAV_RADIUS)
                                                            .justify_start()
                                                            .px(px(8.))
                                                            .w_full()
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .h_flex()
                                                                    .items_center()
                                                                    .gap(px(6.))
                                                                    .when(thread.needs_approval, |row| {
                                                                        row.child(
                                                                            Icon::new(Glyph::Hand)
                                                                                .size(px(12.))
                                                                                .text_color(rgb(c.workflow_active))
                                                                                .flex_shrink_0(),
                                                                        )
                                                                    })
                                                                    .when(
                                                                        !thread.needs_approval && thread.running,
                                                                        |row| {
                                                                            row.child(
                                                                                Icon::new(Glyph::Loader)
                                                                                    .size(px(12.))
                                                                                    .text_color(rgb(c.accent_green))
                                                                                    .flex_shrink_0(),
                                                                            )
                                                                        },
                                                                    )
                                                                    .when(thread.pinned, |row| {
                                                                        row.child(
                                                                            Icon::new(Glyph::Sparkles)
                                                                                .size(px(11.))
                                                                                .text_color(rgb(c.link))
                                                                                .flex_shrink_0(),
                                                                        )
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .min_w_0()
                                                                            .flex_1()
                                                                            .truncate()
                                                                            .text_size(px(12.))
                                                                            .text_color(rgba(c.foreground_subtle))
                                                                            .child(thread.title.clone()),
                                                                    ),
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.open_project_thread(
                                                                    r.clone(),
                                                                    Some(tid.clone()),
                                                                    false,
                                                                    false,
                                                                    cx,
                                                                );
                                                            })),
                                                        ),
                                                )
                                                .child({
                                                    let split_tid = pop_tid.clone();
                                                    let is_split = self.aux_ui.split_session_id.as_deref()
                                                        == Some(split_tid.as_str());
                                                    icon_button(
                                                        format!(
                                                            "proj-split-{}-{}",
                                                            group.root.to_string_lossy(),
                                                            split_tid
                                                        ),
                                                        self.tr("分屏并排打开", "Open in Split Pane"),
                                                        Glyph::PanelRightOpen,
                                                    )
                                                    .w(px(22.))
                                                    .h(px(22.))
                                                    .flex_shrink_0()
                                                    .selected(is_split)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_split_pane_session(
                                                            split_tid.clone(),
                                                            cx,
                                                        );
                                                    }))
                                                })
                                                .child(
                                                    icon_button(
                                                        format!(
                                                            "proj-popout-{}-{}",
                                                            group.root.to_string_lossy(),
                                                            pop_tid
                                                        ),
                                                        pop_lbl,
                                                        Glyph::ExternalLink,
                                                    )
                                                    .w(px(22.))
                                                    .h(px(22.))
                                                    .flex_shrink_0()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.popout_session_live(pop_tid.clone(), cx);
                                                    })),
                                                )
                                        }),
                                    ))
                                })
                        }))
                        .when(
                            self.codex_eco.codex_workspace_unimported > 0 && !self.codex_eco.codex_auto_sync_dismissed,
                            |list| {
                                let count = self.codex_eco.codex_workspace_unimported;
                                let sync_title = match self.language {
                                    Language::Chinese => format!("发现 {count} 条 Codex 会话"),
                                    Language::English => format!("{count} Codex sessions found"),
                                };
                                list.child(
                                    div()
                                        .mx_2()
                                        .mt_2()
                                        .p(px(10.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .bg(rgb(c.card_bg))
                                        .v_flex()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_medium()
                                                        .text_color(rgb(c.text_primary))
                                                        .truncate()
                                                        .child(sync_title),
                                                )
                                                .child(
                                                    Button::new("sidebar-codex-dismiss")
                                                        .ghost()
                                                        .xsmall()
                                                        .w(px(20.))
                                                        .h(px(20.))
                                                        .p_0()
                                                        .icon(Glyph::X)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.codex_eco.codex_auto_sync_dismissed = true;
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    Button::new("sidebar-codex-sync-now")
                                                        .primary()
                                                        .xsmall()
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .rounded(px(6.))
                                                        .disabled(self.codex_import.codex_import_running || self.is_executing)
                                                        .child(self.tr("导入", "Import"))
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.sync_current_workspace_codex_sessions(window, cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new("sidebar-codex-manage")
                                                        .ghost()
                                                        .xsmall()
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .rounded(px(6.))
                                                        .child(self.tr("管理", "Manage"))
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.open_codex_import_wizard(window, cx);
                                                        })),
                                                ),
                                        ),
                                )
                            },
                        )
                        .when(
                            self.codex_eco.codex_workspace_unimported == 0 && !self.codex_eco.codex_auto_sync_dismissed,
                            |list| {
                                let suggested_aliases = self.suggested_codex_workspace_aliases();
                                if suggested_aliases.is_empty() {
                                    return list;
                                }
                                let alias_count: usize =
                                    suggested_aliases.iter().map(|(_, count)| *count).sum();
                                let alias_paths: Vec<PathBuf> = suggested_aliases
                                    .iter()
                                    .map(|(path, _)| path.clone())
                                    .collect();
                                let first_path = suggested_aliases
                                    .first()
                                    .map(|(path, _)| path.display().to_string())
                                    .unwrap_or_default();
                                let path_caption = if suggested_aliases.len() > 1 {
                                    format!("{first_path} (+{})", suggested_aliases.len() - 1)
                                } else {
                                    first_path
                                };
                                let title = match self.language {
                                    Language::Chinese => {
                                        format!("发现 {alias_count} 条历史 Codex 会话")
                                    }
                                    Language::English => {
                                        format!("{alias_count} historical Codex sessions")
                                    }
                                };
                                list.child(
                                    div()
                                        .mx_2()
                                        .mt_2()
                                        .p(px(10.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgba(c.settings_border))
                                        .bg(rgb(c.card_bg))
                                        .v_flex()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_medium()
                                                        .text_color(rgb(c.text_primary))
                                                        .truncate()
                                                        .child(title),
                                                )
                                                .child(
                                                    Button::new("sidebar-codex-alias-dismiss")
                                                        .ghost()
                                                        .xsmall()
                                                        .w(px(20.))
                                                        .h(px(20.))
                                                        .p_0()
                                                        .icon(Glyph::X)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.codex_eco.codex_auto_sync_dismissed = true;
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .truncate()
                                                .child(path_caption),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    Button::new("sidebar-codex-alias-import")
                                                        .primary()
                                                        .xsmall()
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .rounded(px(6.))
                                                        .disabled(
                                                            self.codex_import.codex_import_running
                                                                || self.is_executing,
                                                        )
                                                        .child(self.tr("关联并导入", "Link & Import"))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.bind_codex_aliases_and_sync(
                                                                    alias_paths.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("sidebar-codex-alias-manage")
                                                        .ghost()
                                                        .xsmall()
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .rounded(px(6.))
                                                        .child(self.tr("管理", "Manage"))
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.open_codex_import_wizard(
                                                                    window, cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        ),
                                )
                            },
                        ),
            )
            .child(
                div()
                    .v_flex()
                    .flex_shrink_0()
                    .px_2()
                    .pb_1()
                    .child(
                            div()
                                .px_2()
                                .pt(px(16.))
                                .pb_1()
                                .v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .text_color(rgba(c.foreground_subtlest))
                                        .child(self.tr("任务", "Tasks")),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap(px(2.))
                                        .children(
                                            [
                                                (SidebarStatusFilter::All, self.tr("全部", "All")),
                                                (
                                                    SidebarStatusFilter::Running,
                                                    self.tr("运行中", "Run"),
                                                ),
                                                (
                                                    SidebarStatusFilter::NeedsApproval,
                                                    self.tr("待审批", "Appr"),
                                                ),
                                                (
                                                    SidebarStatusFilter::Unread,
                                                    self.tr("未读", "Unread"),
                                                ),
                                                (
                                                    SidebarStatusFilter::Pinned,
                                                    self.tr("置顶", "Pinned"),
                                                ),
                                            ]
                                            .into_iter()
                                            .map(|(f, lbl)| {
                                                Button::new(format!("sb-filter-{f:?}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(20.))
                                                    .px(px(5.))
                                                    .selected(self.sidebar.sidebar_status_filter == f)
                                                    .child(lbl)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.sidebar.sidebar_status_filter = f;
                                                        this.notify_sidebar(cx);
                                                    }))
                                            }),
                                        )
                                        .child(
                                            Button::new("sb-batch-toggle")
                                                .ghost()
                                                .xsmall()
                                                .h(px(20.))
                                                .px(px(5.))
                                                .selected(self.sidebar.sidebar_batch_mode)
                                                .child(self.tr("批量", "Batch"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_sidebar_batch_mode(cx);
                                                })),
                                        )
                                        .child({
                                            let (sort_zh, sort_en) =
                                                self.preferences.sidebar_sort_mode.label_zh_en();
                                            Button::new("sb-sort-mode-btn")
                                                .ghost()
                                                .xsmall()
                                                .h(px(20.))
                                                .px(px(5.))
                                                .tooltip(self.tr(
                                                    "切换会话排序：最近活跃 / 创建时间 / 标题",
                                                    "Cycle session sort: Recent / Created / Title",
                                                ))
                                                .child(self.tr(sort_zh, sort_en))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.cycle_sidebar_sort_mode_action(cx);
                                                }))
                                        }),
                                )
                                .when(!self.preferences.session_tags.is_empty(), |col| {
                                    let mut all_tags: Vec<String> = self
                                        .preferences
                                        .session_tags
                                        .values()
                                        .flatten()
                                        .cloned()
                                        .collect();
                                    all_tags.sort();
                                    all_tags.dedup();
                                    col.child(
                                        div()
                                            .h_flex()
                                            .flex_wrap()
                                            .gap(px(2.))
                                            .children(all_tags.into_iter().map(|tag| {
                                                let active = self.sidebar.sidebar_tag_filter.as_deref()
                                                    == Some(tag.as_str());
                                                let t_click = tag.clone();
                                                Button::new(format!("sb-tag-filter-{tag}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(18.))
                                                    .px(px(5.))
                                                    .selected(active)
                                                    .child(format!("#{tag}"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.set_sidebar_tag_filter(
                                                            Some(t_click.clone()),
                                                            cx,
                                                        );
                                                    }))
                                            })),
                                    )
                                })
                                .when(
                                    self.sidebar.sidebar_batch_mode && !self.sidebar.sidebar_selected_ids.is_empty(),
                                    |col| {
                                        let count = self.sidebar.sidebar_selected_ids.len();
                                        col.child(
                                            Button::new("sb-batch-archive-btn")
                                                .outline()
                                                .xsmall()
                                                .h(px(22.))
                                                .child(if self.language == Language::Chinese {
                                                    format!("归档已选 ({count})")
                                                } else {
                                                    format!("Archive Selected ({count})")
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.archive_selected_sessions(cx);
                                                })),
                                        )
                                    },
                                ),
                    ),
            );

        if visible_conversations.is_empty() {
            let empty_text = if query.is_empty() {
                self.tr("暂无任务", "No tasks")
            } else {
                self.tr("无匹配会话", "No matching threads")
            };
            root = root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px_5()
                    .py(if query.is_empty() { px(8.) } else { px(12.) })
                    .text_size(px(13.))
                    .text_color(rgba(c.foreground_subtlest))
                    .child(empty_text),
            );
        } else {
            let total = visible_conversations.len();
            if self.scroll_ui.sidebar_sessions_count.get() != total {
                self.scroll_ui.sidebar_sessions_list.reset(total);
                self.scroll_ui.sidebar_sessions_count.set(total);
            }
            let visible_ids: std::sync::Arc<Vec<String>> = std::sync::Arc::new(
                visible_conversations
                    .iter()
                    .map(|entry| entry.id.clone())
                    .collect(),
            );
            let app_entity = cx.entity();
            let colors_copy = *c;
            root = root.child(
                div()
                    .id("history-list")
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .pb_2()
                    .v_flex()
                    .child(
                        gpui::list(
                            self.scroll_ui.sidebar_sessions_list.clone(),
                            move |ix, _window, cx| {
                                let Some(entry_id) = visible_ids.get(ix) else {
                                    return div().into_any_element();
                                };
                                app_entity.update(cx, |this, cx| {
                                    this.render_sidebar_conversation_row(entry_id, &colors_copy, cx)
                                })
                            },
                        )
                        .flex_1()
                        .size_full(),
                    ),
            );
        }

        if archived_count > 0 {
            let toggle_text = if self.sidebar.show_archived_sessions {
                if self.language == Language::Chinese {
                    format!("隐藏已归档 ({archived_count})")
                } else {
                    format!("Hide archived ({archived_count})")
                }
            } else if self.language == Language::Chinese {
                format!("显示已归档 ({archived_count})")
            } else {
                format!("Show archived ({archived_count})")
            };
            root = root.child(
                div().flex_shrink_0().px_2().pb_2().child(
                    Button::new("toggle-archived-sessions")
                        .ghost()
                        .small()
                        .h(px(26.))
                        .justify_start()
                        .px(px(8.))
                        .w_full()
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgba(c.foreground_subtlest))
                                .child(toggle_text),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar.show_archived_sessions =
                                !this.sidebar.show_archived_sessions;
                            this.notify_sidebar(cx);
                        })),
                ),
            );
        }

        root
    }

    fn render_sidebar_conversation_row(
        &self,
        entry_id: &str,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.conversations.iter().find(|e| e.id == entry_id) else {
            return div().into_any_element();
        };
        let id = entry.id.clone();
        let batch_id = entry.id.clone();
        let pin_id = entry.id.clone();
        let rename_id = entry.id.clone();
        let tag_id = entry.id.clone();
        let tag_commit_id = entry.id.clone();
        let fork_id = entry.id.clone();
        let archive_id = entry.id.clone();
        let delete_id = entry.id.clone();
        let app = cx.entity().downgrade();
        let row_tags = self
            .preferences
            .session_tags
            .get(&entry.id)
            .cloned()
            .unwrap_or_default();
        let is_tagging = self.sidebar.tag_editor_session_id.as_deref() == Some(entry.id.as_str());
        let is_batch_selected = self.sidebar.sidebar_selected_ids.contains(&entry.id);
        let tag_label = self.tr("标签", "Tags");
        let (row_pinned, row_archived, row_worktree) = if entry.id == self.session.id {
            (
                self.session.pinned,
                self.session.archived,
                self.session.worktree_branch.is_some(),
            )
        } else if let Some(s) = self.session_history.get(&entry.id) {
            (s.pinned, s.archived, s.worktree_branch.is_some())
        } else if let Some(sum) = self.session_summaries.get(&entry.id) {
            (sum.pinned, sum.archived, sum.worktree_branch.is_some())
        } else {
            (false, false, false)
        };
        let is_renaming = self.sidebar.renaming_session_id.as_deref() == Some(entry.id.as_str());
        let pin_label = if row_pinned {
            self.tr("取消置顶", "Unpin")
        } else {
            self.tr("置顶会话", "Pin thread")
        };
        let rename_label = self.tr("重命名", "Rename");
        let fork_label = self.tr("分叉会话", "Fork session");
        let archive_label = if row_archived {
            self.tr("取消归档", "Unarchive")
        } else {
            self.tr("归档", "Archive")
        };
        let delete_label = self.tr("删除会话", "Delete session");
        let row_executing = self.is_session_executing(&entry.id);
        let row_needs_approval = self.session_needs_approval(&entry.id);
        let row_unread = self.unread_completed_sessions.contains(&entry.id)
            || self
                .auto_state
                .automation_inbox
                .iter()
                .any(|i| !i.archived && i.unread && i.session_id == entry.id);
        let row_queued = self.follow_up_queues.get(&entry.id).map_or(0, Vec::len)
            + self.task_states.get(&entry.id).map_or(0, |s| s.queue.len());
        let row_workflows = self
            .task_states
            .get(&entry.id)
            .map_or(0, |s| s.workflows.len());
        let row_has_error = self
            .task_states
            .get(&entry.id)
            .and_then(|s| s.error.as_deref())
            .is_some_and(|e| {
                crate::workbench::run_notice::parse_iteration_limit_error(e).is_none()
            });
        let row_has_draft = !entry.is_active
            && self
                .draft_state
                .drafts
                .get(&entry.id)
                .is_some_and(|d| !d.trim().is_empty());
        if is_renaming {
            return div()
                .w_full()
                .pb(px(2.))
                .h_flex()
                .items_center()
                .gap(px(4.))
                .px(px(4.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.sidebar.rename_session_input).h(px(28.))),
                )
                .child(
                    icon_button(
                        format!("rename-save-{}", entry.id),
                        self.tr("保存名称", "Save title"),
                        Glyph::Check,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.commit_rename_conversation(cx);
                    })),
                )
                .child(
                    icon_button(
                        format!("rename-cancel-{}", entry.id),
                        self.tr("取消", "Cancel"),
                        Glyph::X,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar.renaming_session_id = None;
                        this.notify_sidebar(cx);
                    })),
                )
                .into_any_element();
        }
        div()
            .w_full()
            .pb(px(2.))
            .v_flex()
            .gap(px(2.))
            .child(
                div()
                    .w_full()
                    .h_flex()
                    .items_center()
                    .gap(px(2.))
                    .when(self.sidebar.sidebar_batch_mode, |row| {
                        row.child(
                            Button::new(format!("batch-sel-{}", entry.id))
                                .ghost()
                                .xsmall()
                                .w(px(20.))
                                .h(px(20.))
                                .p_0()
                                .selected(is_batch_selected)
                                .child(if is_batch_selected { "☑" } else { "☐" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_sidebar_selected(batch_id.clone(), cx);
                                })),
                        )
                    })
                    .child(
                        Button::new(format!("history-{}", entry.id))
                            .ghost()
                            .small()
                            .h(SIDEBAR_HISTORY_ROW_HEIGHT)
                            .rounded(SIDEBAR_NAV_RADIUS)
                            .justify_start()
                            .px(px(8.))
                            .selected(entry.is_active)
                            .toggled(entry.is_active)
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .w_full()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .when(row_needs_approval, |row| {
                                        row.child(
                                            Icon::new(Glyph::Hand)
                                                .size(px(14.))
                                                .flex_shrink_0()
                                                .text_color(rgb(c.workflow_active)),
                                        )
                                    })
                                    .when(!row_needs_approval && row_executing, |row| {
                                        row.child(
                                            Icon::new(Glyph::Loader)
                                                .size(px(14.))
                                                .flex_shrink_0()
                                                .text_color(rgba(c.foreground_subtle)),
                                        )
                                    })
                                    .when(
                                        !row_needs_approval && !row_executing && row_unread,
                                        |row| {
                                            row.child(
                                                div()
                                                    .size(px(7.))
                                                    .flex_shrink_0()
                                                    .rounded_full()
                                                    .bg(rgb(c.accent_green)),
                                            )
                                        },
                                    )
                                    .when(
                                        !row_needs_approval
                                            && !row_executing
                                            && !row_unread
                                            && row_has_error,
                                        |row| {
                                            row.child(
                                                div()
                                                    .size(px(7.))
                                                    .flex_shrink_0()
                                                    .rounded_full()
                                                    .bg(rgb(c.workflow_error)),
                                            )
                                        },
                                    )
                                    .when(row_pinned, |row| {
                                        row.child(
                                            Icon::new(Glyph::Sparkles)
                                                .size(px(12.))
                                                .flex_shrink_0()
                                                .text_color(rgb(c.link)),
                                        )
                                    })
                                    .child({
                                        let display_title = cnx_protocol::clean_session_title_text(
                                            &entry.title,
                                            48,
                                        );
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(14.))
                                            .child(if display_title.is_empty() {
                                                entry.title.clone()
                                            } else {
                                                display_title
                                            })
                                    })
                                    .when(row_has_draft, |row| {
                                        row.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgb(c.workflow_active))
                                                .child(self.tr("草稿", "Draft")),
                                        )
                                    })
                                    .when(row_worktree, |row| {
                                        row.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child("WT"),
                                        )
                                    })
                                    .when(row_queued > 0, |row| {
                                        row.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgb(c.link))
                                                .child(format!("Q:{row_queued}")),
                                        )
                                    })
                                    .when(row_workflows > 0, |row| {
                                        row.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(4.))
                                                .bg(rgba(c.card_user_bg))
                                                .text_size(px(10.))
                                                .text_color(rgb(c.link))
                                                .child(format!("WF:{row_workflows}")),
                                        )
                                    }),
                            )
                            .accessibility_label(entry.title.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_conversation(&id, window, cx)
                            })),
                    )
                    .child(
                        Button::new(format!("history-menu-{}", entry.id))
                            .ghost()
                            .small()
                            .h(px(24.))
                            .w(px(24.))
                            .p_0()
                            .flex_shrink_0()
                            .icon(Glyph::Ellipsis)
                            .disabled(row_executing)
                            .accessibility_label(self.tr("会话操作", "Session actions"))
                            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                                let pin_app = app.clone();
                                let rename_app = app.clone();
                                let tag_app = app.clone();
                                let fork_app = app.clone();
                                let archive_app = app.clone();
                                let del_app = app.clone();
                                let pin_target = pin_id.clone();
                                let rename_target = rename_id.clone();
                                let tag_target = tag_id.clone();
                                let fork_target = fork_id.clone();
                                let archive_target = archive_id.clone();
                                let del_target = delete_id.clone();
                                menu.item(PopupMenuItem::new(pin_label).on_click(
                                    move |_, _, cx| {
                                        let _ = pin_app.update(cx, |this, cx| {
                                            this.toggle_pin_conversation(&pin_target, cx);
                                        });
                                    },
                                ))
                                .item(PopupMenuItem::new(rename_label).on_click(
                                    move |_, window, cx| {
                                        let _ = rename_app.update(cx, |this, cx| {
                                            this.start_rename_conversation(
                                                &rename_target,
                                                window,
                                                cx,
                                            );
                                        });
                                    },
                                ))
                                .item(PopupMenuItem::new(tag_label).on_click(
                                    move |_, window, cx| {
                                        let _ = tag_app.update(cx, |this, cx| {
                                            this.open_tag_editor_for_session(
                                                tag_target.clone(),
                                                window,
                                                cx,
                                            );
                                        });
                                    },
                                ))
                                .item(PopupMenuItem::new(fork_label).on_click(
                                    move |_, window, cx| {
                                        let _ = fork_app.update(cx, |this, cx| {
                                            this.fork_conversation(&fork_target, window, cx);
                                        });
                                    },
                                ))
                                .item(PopupMenuItem::new(archive_label).on_click(
                                    move |_, _, cx| {
                                        let _ = archive_app.update(cx, |this, cx| {
                                            this.toggle_archive_conversation(&archive_target, cx);
                                        });
                                    },
                                ))
                                .item(
                                    PopupMenuItem::new(delete_label).on_click(
                                        move |_, window, cx| {
                                            let _ = del_app.update(cx, |this, cx| {
                                                this.delete_conversation(&del_target, window, cx);
                                            });
                                        },
                                    ),
                                )
                            }),
                    ),
            )
            .when(!row_tags.is_empty(), |col| {
                let sid = entry.id.clone();
                col.child(div().pl(px(8.)).h_flex().flex_wrap().gap(px(2.)).children(
                    row_tags.into_iter().map(|tg| {
                        let s = sid.clone();
                        let t = tg.clone();
                        Button::new(format!("row-tag-{s}-{tg}"))
                            .ghost()
                            .xsmall()
                            .h(px(16.))
                            .px(px(4.))
                            .tooltip(self.tr("点击移除标签", "Click to remove tag"))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(c.link))
                                    .child(format!("#{tg} ×")),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_session_tag(&s, &t, cx);
                            }))
                    }),
                ))
            })
            .when(is_tagging, |col| {
                col.child(
                    div()
                        .px(px(4.))
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.sidebar.tag_input).h(px(24.))),
                        )
                        .child(
                            Button::new(format!("tag-add-{}", entry.id))
                                .outline()
                                .xsmall()
                                .child(self.tr("添加", "Add"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.add_tag_from_input(&tag_commit_id, window, cx);
                                })),
                        )
                        .child(
                            icon_button(
                                format!("tag-close-{}", entry.id),
                                self.tr("关闭", "Close"),
                                Glyph::X,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar.tag_editor_session_id = None;
                                this.notify_sidebar(cx);
                            })),
                        ),
                )
            })
            .into_any_element()
    }
}
