use super::*;

impl PiDesktopApp {
    pub(super) fn files_browser_tree_col(
        &self,
        is_remote: bool,
        rows: &std::sync::Arc<Vec<file_browser::FileTreeRow>>,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        if is_remote {
            div()
                .id("file-browser-tree")
                .w(px(155.))
                .flex_shrink_0()
                .h_full()
                .overflow_y_scroll()
                .border_r_1()
                .border_color(rgba(colors.card_border))
                .p_2()
                .v_flex()
                .gap(px(1.))
                .child({
                    let remote_files = &self.sync_remote.remote_files_cache;
                    div()
                        .v_flex()
                        .gap(px(1.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .px(px(4.))
                                .pb(px(4.))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(colors.accent_green))
                                        .child(self.tr("远端容器文件", "Remote Container")),
                                )
                                .child(
                                    Button::new("remote-files-refresh")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("刷新", "Sync"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_review(cx);
                                        })),
                                ),
                        )
                        .children(remote_files.iter().map(|rel| {
                            let selected =
                                self.ws_ops.selected_preview_file.as_deref() == Some(rel.as_str());
                            let rel_click = rel.clone();
                            Button::new(format!("rfb-{rel}"))
                                .ghost()
                                .xsmall()
                                .w_full()
                                .h(px(24.))
                                .px(px(6.))
                                .justify_start()
                                .selected(selected)
                                .child(div().text_size(px(11.)).truncate().child(rel.clone()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_remote_file_preview(rel_click.clone(), cx);
                                }))
                        }))
                })
        } else {
            let app_tree = cx.entity();
            let rows_arc = rows.clone();
            let selected_preview = self.ws_ops.selected_preview_file.clone();
            let colors_tree = *colors;
            let dark_tree = Theme::global(cx).is_dark();
            let create_open = self.overlay_ui.file_tree_create_open;
            let show_dotfiles = self.ws_ops.file_tree_show_dotfiles;
            let env_open = self.dev_tools.env_editor_open;
            let stats_open = self.dev_tools.workspace_stats_open;
            let deps_open = self.dev_tools.ws_deps_open;
            let caches_open = self.dev_tools.ws_caches_open;
            let is_zh = self.language == Language::Chinese;
            let app_menu = cx.entity().downgrade();
            div()
                .id("file-browser-tree")
                .w(px(195.))
                .flex_shrink_0()
                .h_full()
                .min_h_0()
                .border_r_1()
                .border_color(rgba(colors.card_border))
                .v_flex()
                .child(
                    div()
                        .v_flex()
                        .gap(px(4.))
                        .p(px(6.))
                        .border_b_1()
                        .border_color(rgba(colors.card_border))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(div().flex_1().min_w_0().child(
                                    Input::new(&self.ws_ops.file_tree_filter_input).h(px(24.)),
                                ))
                                .child(
                                    Button::new("fb-toggle-create-row")
                                        .ghost()
                                        .xsmall()
                                        .h(px(24.))
                                        .w(px(24.))
                                        .rounded(px(6.))
                                        .selected(create_open)
                                        .tooltip(self.tr("新建文件或目录", "New File or Folder"))
                                        .child(Icon::new(Glyph::Plus).size(px(12.)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.overlay_ui.file_tree_create_open =
                                                !this.overlay_ui.file_tree_create_open;
                                            this.notify_review(cx);
                                        })),
                                )
                                .child(
                                    Button::new("fb-tools-more-menu")
                                        .ghost()
                                        .xsmall()
                                        .h(px(24.))
                                        .w(px(24.))
                                        .rounded(px(6.))
                                        .selected(
                                            env_open || stats_open || deps_open || caches_open,
                                        )
                                        .tooltip(self.tr("工作区工具菜单", "Workspace Tools"))
                                        .child(Icon::new(Glyph::Ellipsis).size(px(12.)))
                                        .dropdown_menu_with_anchor(
                                            Anchor::BottomRight,
                                            move |menu, _window, _cx| {
                                                let e1 = app_menu.clone();
                                                let e2 = app_menu.clone();
                                                let e3 = app_menu.clone();
                                                let e4 = app_menu.clone();
                                                let e5 = app_menu.clone();
                                                let e6 = app_menu.clone();
                                                menu.item(
                                                    PopupMenuItem::new(if is_zh {
                                                        "显示隐藏文件 (.*)"
                                                    } else {
                                                        "Show Dotfiles (.*)"
                                                    })
                                                    .checked(show_dotfiles)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e1.update(cx, |this, cx| {
                                                            this.toggle_file_tree_dotfiles(cx);
                                                        });
                                                    }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(if is_zh {
                                                        "脱敏 .env 编辑器"
                                                    } else {
                                                        "Masked .env Editor"
                                                    })
                                                    .checked(env_open)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e2.update(cx, |this, cx| {
                                                            this.toggle_env_editor_action(cx);
                                                        });
                                                    }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(if is_zh {
                                                        "代码行数与大文件统计"
                                                    } else {
                                                        "Workspace LOC & Stats"
                                                    })
                                                    .checked(stats_open)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e3.update(cx, |this, cx| {
                                                            this.dev_tools.workspace_stats_open =
                                                                !this.dev_tools.workspace_stats_open;
                                                            if this.dev_tools.workspace_stats_open
                                                                && this.dev_tools.workspace_stats.is_none()
                                                            {
                                                                this.refresh_workspace_stats_action(cx);
                                                            } else {
                                                                this.notify_review(cx);
                                                            }
                                                        });
                                                    }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(if is_zh {
                                                        "依赖清单与过时检查"
                                                    } else {
                                                        "Manifest Deps & Outdated"
                                                    })
                                                    .checked(deps_open)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e4.update(cx, |this, cx| {
                                                            this.dev_tools.ws_deps_open =
                                                                !this.dev_tools.ws_deps_open;
                                                            if this.dev_tools.ws_deps_open
                                                                && this.dev_tools.ws_deps_report.is_none()
                                                            {
                                                                this.inspect_workspace_deps_action(cx);
                                                            } else {
                                                                this.notify_review(cx);
                                                            }
                                                        });
                                                    }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(if is_zh {
                                                        "构建缓存清理器"
                                                    } else {
                                                        "Build Cache Cleaner"
                                                    })
                                                    .checked(caches_open)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e5.update(cx, |this, cx| {
                                                            this.dev_tools.ws_caches_open =
                                                                !this.dev_tools.ws_caches_open;
                                                            if this.dev_tools.ws_caches_open
                                                                && this.dev_tools.ws_caches.is_empty()
                                                            {
                                                                this.scan_workspace_caches_action(cx);
                                                            } else {
                                                                this.notify_review(cx);
                                                            }
                                                        });
                                                    }),
                                                )
                                                .separator()
                                                .item(
                                                    PopupMenuItem::new(if is_zh {
                                                        "刷新文件树"
                                                    } else {
                                                        "Refresh File Tree"
                                                    })
                                                    .on_click(move |_, _, cx| {
                                                        let _ = e6.update(cx, |this, cx| {
                                                            *this.caches.file_tree_cache.borrow_mut() = None;
                                                            this.refresh_review(cx);
                                                        });
                                                    }),
                                                )
                                            },
                                        ),
                                ),
                        )
                        .when(create_open, |col| {
                            col.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(div().flex_1().min_w_0().child(
                                        Input::new(&self.ws_ops.file_tree_new_path_input).h(px(24.)),
                                    ))
                                    .child(
                                        Button::new("fb-new-file-btn")
                                            .ghost()
                                            .xsmall()
                                            .rounded(px(6.))
                                            .tooltip(self.tr("新建文件", "New File"))
                                            .child(self.tr("文件", "File"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.create_file_tree_entry_action(false, window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("fb-new-dir-btn")
                                            .ghost()
                                            .xsmall()
                                            .rounded(px(6.))
                                            .tooltip(self.tr("新建目录", "New Folder"))
                                            .child(self.tr("目录", "Dir"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.create_file_tree_entry_action(true, window, cx);
                                            })),
                                    ),
                            )
                        })
                        .when(!self.ws_ops.file_tree_notice.is_empty(), |col| {
                            col.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .truncate()
                                    .child(self.ws_ops.file_tree_notice.clone()),
                            )
                        }),
                )
                .child(
                    gpui::uniform_list(
                        "file-browser-tree-list",
                        rows_arc.len(),
                        move |range, _window, _cx| {
                            range
                                .map(|idx| {
                                    let row = &rows_arc[idx];
                                    let rel = row.rel_path.clone();
                                    let rel_mention = rel.clone();
                                    let is_dir = row.is_dir;
                                    let row_git_status = row.git_status;
                                    let selected = !is_dir
                                        && selected_preview.as_deref() == Some(rel.as_str());
                                    let (git_fg, git_strikethrough, git_badge, git_dot) =
                                        Self::file_tree_git_visuals(
                                            row_git_status,
                                            is_dir,
                                            selected,
                                            &colors_tree,
                                        );
                                    let pad_left = px(6. + (row.depth as f32) * 10.);
                                    let app_click = app_tree.clone();
                                    let app_mention = app_tree.clone();
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .pb(px(1.))
                                        .child(
                                            Button::new(format!("fb-{}", row.rel_path))
                                                .ghost()
                                                .xsmall()
                                                .flex_1()
                                                .min_w_0()
                                                .h(px(24.))
                                                .pl(pad_left)
                                                .pr(px(4.))
                                                .justify_start()
                                                .selected(selected)
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap(px(4.))
                                                        .min_w_0()
                                                        .child(if is_dir {
                                                            Icon::new(if row.expanded {
                                                                Glyph::ChevronDown
                                                            } else {
                                                                Glyph::ChevronRight
                                                            })
                                                            .size(px(11.))
                                                            .flex_shrink_0()
                                                            .into_any_element()
                                                        } else {
                                                            crate::brand_icons::file_type_icon(
                                                                &row.name,
                                                                12.,
                                                                dark_tree,
                                                            )
                                                            .into_any_element()
                                                        })
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .text_color(git_fg)
                                                                .when(git_strikethrough, |el| el.line_through())
                                                                .truncate()
                                                                .child(row.name.clone()),
                                                        )
                                                        .when_some(git_badge, |el, (btxt, bfg)| {
                                                            el.child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .pl(px(4.))
                                                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                                                    .text_size(px(9.5))
                                                                    .text_color(bfg)
                                                                    .child(btxt),
                                                            )
                                                        })
                                                        .when(git_dot, |el| {
                                                            el.child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .ml(px(4.))
                                                                    .w(px(6.))
                                                                    .h(px(6.))
                                                                    .rounded_full()
                                                                    .bg(rgb(colors_tree.git_descendant)),
                                                            )
                                                        }),
                                                )
                                                .on_click(move |_, _, cx| {
                                                    app_click.update(cx, |this, cx| {
                                                        if is_dir {
                                                            this.toggle_file_tree_dir(
                                                                rel.clone(),
                                                                cx,
                                                            );
                                                        } else {
                                                            this.open_file_preview(rel.clone(), cx);
                                                        }
                                                    });
                                                }),
                                        )
                                        .when(!is_dir, |r| {
                                            r.child(
                                                Button::new(format!("fb-at-{}", row.rel_path))
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(22.))
                                                    .px(px(4.))
                                                    .child("@")
                                                    .on_click(move |_, window, cx| {
                                                        app_mention.update(cx, |this, cx| {
                                                            this.mention_file_in_composer(
                                                                rel_mention.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                        })
                                        .into_any_element()
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .flex_1()
                    .size_full()
                    .p_2(),
                )
        }
    }

    fn file_tree_git_visuals(
        git_status: file_browser::FileGitStatus,
        is_dir: bool,
        selected: bool,
        colors: &ThemeColors,
    ) -> (gpui::Rgba, bool, Option<(&'static str, gpui::Rgba)>, bool) {
        use file_browser::FileGitStatus;
        let default_fg = if selected {
            rgb(colors.text_primary)
        } else {
            rgb(colors.muted_foreground)
        };
        match git_status {
            FileGitStatus::Modified => (
                rgb(colors.git_modified),
                false,
                if is_dir {
                    None
                } else {
                    Some(("M", rgb(colors.git_modified)))
                },
                is_dir,
            ),
            FileGitStatus::Added => (
                rgb(colors.git_added),
                false,
                if is_dir {
                    None
                } else {
                    Some(("A", rgb(colors.git_added)))
                },
                is_dir,
            ),
            FileGitStatus::Deleted => (
                rgb(colors.git_deleted),
                true,
                if is_dir {
                    None
                } else {
                    Some(("D", rgb(colors.git_deleted)))
                },
                false,
            ),
            FileGitStatus::Renamed => (
                rgb(colors.git_renamed),
                false,
                if is_dir {
                    None
                } else {
                    Some(("R", rgb(colors.git_renamed)))
                },
                is_dir,
            ),
            FileGitStatus::Untracked => (
                rgb(colors.git_untracked),
                false,
                if is_dir {
                    None
                } else {
                    Some(("U", rgb(colors.git_untracked)))
                },
                is_dir,
            ),
            FileGitStatus::Ignored => (rgba(colors.git_ignored), false, None, false),
            FileGitStatus::Descendant => (default_fg, false, None, is_dir),
            FileGitStatus::None => (default_fg, false, None, false),
        }
    }
}
