use super::*;

impl PiDesktopApp {
    pub fn terminal_drawer(
        &self,
        colors: &ThemeColors,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dark = Theme::global(cx).is_dark();
        let show_logs = self.pty_manager.show_agent_logs;
        let close = icon_button("terminal-close", self.tr("关闭", "Close"), Glyph::X)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_terminal(cx)));
        let mut active_pty_snapshot: Option<(
            u64,
            u64,
            std::sync::Arc<Vec<crate::pty_terminal::CachedPtyLine>>,
        )> = None;

        let body = if show_logs {
            let outputs: Vec<&pi_agent_core::ToolResult> = self
                .session
                .messages
                .iter()
                .filter_map(|message| message.tool_result.as_ref())
                .filter(|tool| tool.name == "bash")
                .collect();
            let state = command_drawer_state(!outputs.is_empty(), self.is_executing);
            match state {
                CommandDrawerState::Empty | CommandDrawerState::Running if outputs.is_empty() => {
                    self.terminal_status_surface(
                        colors,
                        if state == CommandDrawerState::Running {
                            self.tr("正在运行命令…", "Running command…")
                        } else {
                            self.tr("尚无 Agent bash 日志。", "No Agent bash tool logs yet.")
                        },
                    )
                }
                _ => {
                    let output_scroll = self.terminal_ui.terminal_output_scroll.clone();
                    div()
                        .id("terminal-output")
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_2()
                        .overflow_y_scroll()
                        .track_scroll(&self.terminal_ui.terminal_output_scroll)
                        .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                            let delta_y = event.delta.pixel_delta(window.line_height()).y / px(1.);
                            let offset = -output_scroll.offset().y / px(1.);
                            let maximum = output_scroll.max_offset().y / px(1.);
                            if crate::transcript_scroll::nested_wheel_captures(
                                delta_y, offset, maximum,
                            ) {
                                cx.stop_propagation();
                            }
                        })
                        .children(outputs.into_iter().map(|tool| {
                            let border = if tool.is_error {
                                colors.destructive_border
                            } else {
                                colors.settings_border
                            };
                            let text_color = if tool.is_error {
                                rgb(colors.workflow_error)
                            } else {
                                rgba(colors.foreground_subtle)
                            };
                            let background = if tool.is_error {
                                rgba(colors.destructive_surface)
                            } else {
                                rgb(colors.root_bg)
                            };
                            div()
                                .flex_shrink_0()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgba(border))
                                .bg(background)
                                .p_2()
                                .child(
                                    div()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(14.))
                                        .line_height(px(20.))
                                        .text_color(text_color)
                                        .child(gpui_kit::base::SelectableText::new(
                                            format!("terminal-{}", tool.tool_call_id),
                                            tool.output.clone(),
                                        )),
                                )
                        }))
                        .into_any_element()
                }
            }
        } else if let Some(tab) = self.pty_manager.active_tab() {
            let approx_rows = ((height / px(18.)).floor() as u16).max(8);
            let _ = tab.resize(approx_rows, 110);
            let term_raw = self.terminal_ui.terminal_search_input.read(cx).value();
            let term_trimmed = term_raw.trim();
            let term_query = if term_trimmed.is_empty() {
                String::new()
            } else {
                term_trimmed.to_lowercase()
            };
            let lines = tab.snapshot_styled_lines_cached(dark);
            let tab_hash = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                tab.id.hash(&mut h);
                h.finish()
            };
            let ver = tab.output_version();
            active_pty_snapshot = Some((tab_hash, ver, std::sync::Arc::clone(&lines)));
            let matched_indices: Option<std::sync::Arc<Vec<usize>>> = if term_query.is_empty() {
                None
            } else {
                let cached = self
                    .caches
                    .terminal_search_cache
                    .borrow()
                    .as_ref()
                    .and_then(|(th, cached_ver, q, idxs)| {
                        (*th == tab_hash && *cached_ver == ver && q == &term_query)
                            .then(|| std::sync::Arc::clone(idxs))
                    });
                if let Some(hit) = cached {
                    Some(hit)
                } else {
                    let built = std::sync::Arc::new(
                        lines
                            .iter()
                            .enumerate()
                            .filter_map(|(i, l)| {
                                pi_protocol::util::contains_ignore_case(&l.text, &term_query)
                                    .then_some(i)
                            })
                            .collect(),
                    );
                    *self.caches.terminal_search_cache.borrow_mut() = Some((
                        tab_hash,
                        ver,
                        term_query.clone(),
                        std::sync::Arc::clone(&built),
                    ));
                    Some(built)
                }
            };
            let visible_count = matched_indices.as_ref().map_or(lines.len(), |v| v.len());
            if term_query.is_empty() && self.terminal_ui.terminal_last_ver.get() != (tab_hash, ver)
            {
                self.terminal_ui.terminal_last_ver.set((tab_hash, ver));
                self.terminal_ui.terminal_pty_scroll.scroll_to_bottom();
            }
            let split_tab = self
                .terminal_ui
                .terminal_split_tab_id
                .as_deref()
                .filter(|id| *id != tab.id)
                .and_then(|id| self.pty_manager.tabs.iter().find(|t| t.id == id));
            let focus_handle = self.terminal_ui.terminal_pty_focus.clone();
            let app_entity = cx.entity();
            let mono_font = cx.theme().mono_font_family.clone();
            let card_border = colors.card_border;
            let root_bg = colors.root_bg;
            let text_primary = colors.text_primary;
            let render_pty_box =
                |pane_id: &'static str,
                 pane_lines: std::sync::Arc<Vec<crate::pty_terminal::CachedPtyLine>>,
                 indices: Option<std::sync::Arc<Vec<usize>>>,
                 scroll_handle: &gpui::UniformListScrollHandle| {
                    let count = indices.as_ref().map_or(pane_lines.len(), |v| v.len());
                    let app_list = app_entity.clone();
                    gpui::uniform_list(pane_id, count, move |range, _window, _cx| {
                        range
                            .map(|pos| {
                                let lidx = indices.as_ref().map_or(pos, |idxs| idxs[pos]);
                                let line = &pane_lines[lidx];
                                let app_jump = app_list.clone();
                                div()
                                    .h(px(18.))
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_color(rgb(text_primary))
                                            .child(
                                                gpui::StyledText::new(line.text.clone())
                                                    .with_highlights(
                                                        line.highlights.iter().cloned(),
                                                    ),
                                            ),
                                    )
                                    .when_some(line.file_ref.clone(), |row, (fpath, fline)| {
                                        row.child(
                                            Button::new(format!("{pane_id}-jump-{lidx}"))
                                                .ghost()
                                                .xsmall()
                                                .child(format!("↗ :{fline}"))
                                                .on_click(move |_, _, cx| {
                                                    app_jump.update(cx, |this, cx| {
                                                        this.open_file_preview_at_line(
                                                            fpath.clone(),
                                                            fline,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                    })
                                    .when_some(line.url_ref.clone(), |row, url| {
                                        row.child(
                                            Button::new(format!("{pane_id}-url-{lidx}"))
                                                .ghost()
                                                .xsmall()
                                                .icon(Glyph::ExternalLink)
                                                .on_click(move |_, _, _| {
                                                    let _ = crate::open_external::open_external_url(
                                                        &url,
                                                    );
                                                }),
                                        )
                                    })
                                    .into_any_element()
                            })
                            .collect::<Vec<_>>()
                    })
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(card_border))
                    .bg(rgb(root_bg))
                    .p_2()
                    .font_family(mono_font.clone())
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .track_scroll(scroll_handle)
                };
            if visible_count == 0 && split_tab.is_none() && !tab.has_output() {
                self.terminal_status_surface(
                    colors,
                    format!(
                        "{} ({})",
                        self.tr(
                            "交互式 PTY 终端已就绪，在下方输入或点击终端直接按键",
                            "Interactive PTY ready — type below or click terminal to send keys"
                        ),
                        tab.cwd.display()
                    ),
                )
            } else {
                let split_el = split_tab.map(|st| {
                    let _ = st.resize(approx_rows, 80);
                    let shash = {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        st.id.hash(&mut h);
                        h.finish()
                    };
                    let sver = st.output_version();
                    if self.terminal_ui.terminal_split_last_ver.get() != (shash, sver) {
                        self.terminal_ui.terminal_split_last_ver.set((shash, sver));
                        self.terminal_ui.terminal_split_scroll.scroll_to_bottom();
                    }
                    let slines = st.snapshot_styled_lines_cached(dark);
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .v_flex()
                        .child(render_pty_box(
                            "terminal-pty-split-output",
                            slines,
                            None,
                            &self.terminal_ui.terminal_split_scroll,
                        ))
                });
                let primary_el = div()
                    .id("terminal-pty-wrap")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .v_flex()
                    .track_focus(&self.terminal_ui.terminal_pty_focus)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |_, _, window, cx| {
                            window.focus(&focus_handle, cx);
                        }),
                    )
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        this.handle_terminal_pty_key_down(event, cx);
                        cx.stop_propagation();
                    }))
                    .child(render_pty_box(
                        "terminal-pty-output",
                        lines,
                        matched_indices,
                        &self.terminal_ui.terminal_pty_scroll,
                    ));
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .child(primary_el)
                    .children(split_el)
                    .into_any_element()
            }
        } else {
            self.terminal_status_surface(
                colors,
                self.tr("点击 + 打开新终端会话", "Click + to open a new PTY tab"),
            )
        };

        let active_tab_id = self.pty_manager.active_tab_id.clone();
        div()
            .w_full()
            .h(height)
            .flex_shrink_0()
            .overflow_hidden()
            .p_3()
            .border_t_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.card_bg))
            .v_flex()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(heading(self.tr("终端", "Terminal")))
                    .when(!show_logs, |hdr| {
                        hdr.children(self.pty_manager.tabs.iter().map(|t| {
                            let tid = t.id.clone();
                            let close_tid = t.id.clone();
                            let selected = active_tab_id.as_deref() == Some(t.id.as_str());
                            let cwd_now = t.display_cwd();
                            let cwd_short = cwd_now
                                .file_name()
                                .and_then(|n| n.to_str())
                                .filter(|s| !s.is_empty())
                                .unwrap_or("");
                            let exit_badge = match t.last_exit_code() {
                                Some(0) => " ✓".to_string(),
                                Some(code) => format!(" ✗{code}"),
                                None => String::new(),
                            };
                            let tab_label = if cwd_short.is_empty() {
                                format!("{}{}", t.title, exit_badge)
                            } else {
                                format!("{} · {}{}", t.title, cwd_short, exit_badge)
                            };
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    Button::new(format!("pty-tab-{}", t.id))
                                        .ghost()
                                        .xsmall()
                                        .selected(selected)
                                        .tooltip(cwd_now.display().to_string())
                                        .child(tab_label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.pty_manager.active_tab_id = Some(tid.clone());
                                            this.notify_terminal(cx);
                                        })),
                                )
                                .when(self.pty_manager.tabs.len() > 1, |row| {
                                    row.child(
                                        Button::new(format!("pty-close-{}", t.id))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::X)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pty_manager.close_tab(&close_tid);
                                                this.notify_terminal(cx);
                                            })),
                                    )
                                })
                        }))
                        .child(
                            icon_button(
                                "pty-new-tab",
                                self.tr("新建终端标签", "New terminal tab"),
                                Glyph::Plus,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                let cwd = this.active_workspace_dir();
                                let _ = this.pty_manager.open_tab(&cwd);
                                this.start_pty_poller(cx);
                                this.notify_terminal(cx);
                            })),
                        )
                        .child(
                            Button::new("pty-dup-tab")
                                .ghost()
                                .xsmall()
                                .tooltip(self.tr("按当前目录克隆终端", "Clone tab in tracked CWD"))
                                .child(self.tr("克隆", "Clone"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.duplicate_active_terminal_tab_action(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-restart-tab")
                                .ghost()
                                .xsmall()
                                .tooltip(self.tr("原地重启当前 Shell", "Restart active Shell"))
                                .child(self.tr("重启", "Restart"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.restart_active_terminal_tab_action(cx);
                                })),
                        )
                        .child(
                            div()
                                .w(px(88.))
                                .child(Input::new(&self.terminal_ui.pty_rename_input).h(px(22.))),
                        )
                        .child(
                            Button::new("pty-rename-btn")
                                .ghost()
                                .xsmall()
                                .child(self.tr("改名", "Rename"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.rename_active_terminal_tab_action(window, cx);
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .when(!show_logs, |hdr| {
                        hdr.child(
                            div().w(px(130.)).child(
                                Input::new(&self.terminal_ui.terminal_search_input).h(px(24.)),
                            ),
                        )
                        .child(
                            Button::new("pty-split-btn")
                                .ghost()
                                .xsmall()
                                .selected(self.terminal_ui.terminal_split_tab_id.is_some())
                                .child(self.tr("分屏", "Split"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_terminal_split_tab(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-ask-ai-btn")
                                .secondary()
                                .xsmall()
                                .disabled(self.is_executing)
                                .child(self.tr("AI 修报错", "Ask AI to Fix"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ask_ai_to_fix_terminal_output(cx);
                                })),
                        )
                        .child(
                            Button::new("term-export-log")
                                .ghost()
                                .xsmall()
                                .tooltip(self.tr(
                                    "导出终端缓冲到工作区 .log 文件",
                                    "Export terminal buffer to workspace .log file",
                                ))
                                .child(self.tr("导出日志", "Export Log"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.export_active_terminal_log_action(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-tab-key")
                                .ghost()
                                .xsmall()
                                .child("Tab")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_tab();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-up-key")
                                .ghost()
                                .xsmall()
                                .child("↑")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_up_arrow();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-down-key")
                                .ghost()
                                .xsmall()
                                .child("↓")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_down_arrow();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-ctrl-c")
                                .ghost()
                                .xsmall()
                                .child("Ctrl+C")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_ctrl_c();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-ctrl-d")
                                .ghost()
                                .xsmall()
                                .child("Ctrl+D")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_ctrl_d();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-ctrl-l")
                                .ghost()
                                .xsmall()
                                .child("Ctrl+L")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let _ = tab.send_ctrl_l();
                                    }
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-copy")
                                .ghost()
                                .xsmall()
                                .child(self.tr("复制", "Copy"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(tab) = this.pty_manager.active_tab() {
                                        let text = tab.tail_plain_text(200);
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            text,
                                        ));
                                    }
                                })),
                        )
                        .child(
                            Button::new("pty-clear")
                                .ghost()
                                .xsmall()
                                .child(self.tr("清空", "Clear"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_active_terminal_action(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-sync-cwd")
                                .ghost()
                                .xsmall()
                                .tooltip(self.tr(
                                    "切换至当前工作区/Worktree目录",
                                    "cd into active workspace/worktree",
                                ))
                                .child("Sync CWD")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sync_active_terminal_cwd_action(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-broadcast-toggle")
                                .ghost()
                                .xsmall()
                                .selected(self.terminal_ui.terminal_broadcast_open)
                                .child(self.tr("广播", "Broadcast"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.terminal_ui.terminal_broadcast_open =
                                        !this.terminal_ui.terminal_broadcast_open;
                                    this.notify_terminal(cx);
                                })),
                        )
                        .child(
                            Button::new("pty-snippets-toggle")
                                .ghost()
                                .xsmall()
                                .selected(self.terminal_ui.pty_snippets_open)
                                .child(self.tr("命令库", "Snippets"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_pty_snippets_action(window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("terminal-mode-toggle")
                            .ghost()
                            .xsmall()
                            .selected(show_logs)
                            .child(if show_logs {
                                self.tr("切回 PTY", "Back to PTY")
                            } else {
                                self.tr("Agent 日志", "Agent Logs")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pty_manager.show_agent_logs =
                                    !this.pty_manager.show_agent_logs;
                                if !this.pty_manager.show_agent_logs {
                                    let cwd = this.active_workspace_dir();
                                    let _ = this.pty_manager.ensure_tab(&cwd);
                                    this.start_pty_poller(cx);
                                }
                                this.notify_terminal(cx);
                            })),
                    )
                    .child(close),
            )
            .child({
                let ws_key = self.active_workspace_dir().display().to_string();
                let saved_actions = self
                    .preferences
                    .saved_terminal_actions
                    .get(&ws_key)
                    .cloned()
                    .unwrap_or_default();
                div()
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .children(self.dev_preview.project_tasks.iter().take(6).map(|task| {
                                let cmd = task.command.clone();
                                Button::new(format!("term-proj-task-{}", task.id))
                                    .ghost()
                                    .xsmall()
                                    .tooltip(format!("{} ({})", task.command, task.source))
                                    .child(format!("▷ {}", task.label))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_saved_terminal_action(cmd.clone(), cx);
                                    }))
                            }))
                            .child(
                                Button::new("term-proj-task-refresh")
                                    .ghost()
                                    .xsmall()
                                    .tooltip(self.tr("重新扫描项目任务", "Rescan project tasks"))
                                    .child(self.tr("扫描任务", "Scan"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_project_tasks(cx);
                                    })),
                            )
                            .children(saved_actions.into_iter().map(|act| {
                                let cmd = act.command.clone();
                                let del_id = act.id.clone();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(colors.card_border))
                                    .bg(rgba(colors.card_user_bg))
                                    .child(
                                        Button::new(format!("term-act-run-{}", act.id))
                                            .ghost()
                                            .xsmall()
                                            .child(act.label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_saved_terminal_action(cmd.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("term-act-del-{}", act.id))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::X)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.delete_terminal_action(&del_id, cx);
                                            })),
                                    )
                            }))
                            .child(
                                Button::new("term-act-toggle-new")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.terminal_ui.terminal_action_editor_open)
                                    .child(self.tr("+ 快捷命令", "+ Action"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.terminal_ui.terminal_action_editor_open =
                                            !this.terminal_ui.terminal_action_editor_open;
                                        this.notify_terminal(cx);
                                    })),
                            ),
                    )
                    .when(self.terminal_ui.terminal_action_editor_open, |col| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(div().w(px(120.)).child(Input::new(
                                    &self.terminal_ui.terminal_action_label_input,
                                )))
                                .child(
                                    div().flex_1().child(Input::new(
                                        &self.terminal_ui.terminal_action_cmd_input,
                                    )),
                                )
                                .child(
                                    Button::new("term-act-save-btn")
                                        .primary()
                                        .xsmall()
                                        .child(self.tr("保存", "Save"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_terminal_action(window, cx);
                                        })),
                                ),
                        )
                    })
            })
            .child(self.agent_processes_strip(colors, cx))
            .when(
                self.terminal_ui.terminal_broadcast_open && !show_logs,
                |col| {
                    col.child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .child(div().flex_1().child(
                                Input::new(&self.terminal_ui.terminal_broadcast_input).h(px(24.)),
                            ))
                            .child(
                                Button::new("pty-bcast-send-btn")
                                    .primary()
                                    .xsmall()
                                    .child(self.tr("全发", "Send All"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.broadcast_terminal_command_action(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("pty-bcast-ctrlc-btn")
                                    .danger()
                                    .xsmall()
                                    .child("Ctrl+C All")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.broadcast_terminal_ctrl_c_action(cx);
                                    })),
                            ),
                    )
                },
            )
            .when(!show_logs, |col| {
                let ws = self.active_workspace_dir();
                let pty_refs: std::sync::Arc<Vec<file_browser::ExtractedFileRef>> =
                    if let Some((tab_hash, ver, lines)) = active_pty_snapshot {
                        let cached_exact =
                            self.caches.pty_file_refs_cache.borrow().as_ref().and_then(
                                |(ch, cver, cws, refs)| {
                                    (*ch == tab_hash && *cver == ver && cws == &ws)
                                        .then(|| std::sync::Arc::clone(refs))
                                },
                            );
                        if let Some(hit) = cached_exact {
                            hit
                        } else {
                            let stale_or_empty = self
                                .caches
                                .pty_file_refs_cache
                                .borrow()
                                .as_ref()
                                .and_then(|(ch, _, cws, refs)| {
                                    (*ch == tab_hash && cws == &ws)
                                        .then(|| std::sync::Arc::clone(refs))
                                })
                                .unwrap_or_else(|| std::sync::Arc::new(Vec::new()));
                            if !lines.is_empty()
                                && self.caches.pty_file_refs_inflight.get() != Some((tab_hash, ver))
                            {
                                self.caches
                                    .pty_file_refs_inflight
                                    .set(Some((tab_hash, ver)));
                                let ws_bg = ws.clone();
                                let lines_bg = lines;
                                let worker = self.runtime.spawn_blocking(move || {
                                    let start = lines_bg.len().saturating_sub(50);
                                    let mut tail_txt = String::new();
                                    for (idx, line) in lines_bg[start..].iter().enumerate() {
                                        if idx > 0 {
                                            tail_txt.push('\n');
                                        }
                                        tail_txt.push_str(line.text.as_ref());
                                    }
                                    file_browser::extract_workspace_file_refs(&ws_bg, &tail_txt, 6)
                                });
                                cx.spawn(async move |this, cx| {
                                    let res = worker.await;
                                    let _ = this.update(cx, |this, cx| {
                                        if this.caches.pty_file_refs_inflight.get()
                                            == Some((tab_hash, ver))
                                        {
                                            this.caches.pty_file_refs_inflight.set(None);
                                        }
                                        if let Ok(refs) = res {
                                            let changed = this
                                                .caches
                                                .pty_file_refs_cache
                                                .borrow()
                                                .as_ref()
                                                .is_none_or(|(pth, _, pws, prev)| {
                                                    let shown = if *pth == tab_hash && pws == &ws {
                                                        prev.as_slice()
                                                    } else {
                                                        &[]
                                                    };
                                                    shown != refs.as_slice()
                                                });
                                            *this.caches.pty_file_refs_cache.borrow_mut() = Some((
                                                tab_hash,
                                                ver,
                                                ws,
                                                std::sync::Arc::new(refs),
                                            ));
                                            if changed {
                                                this.notify_terminal(cx);
                                            }
                                        }
                                    });
                                })
                                .detach();
                            }
                            stale_or_empty
                        }
                    } else {
                        std::sync::Arc::new(Vec::new())
                    };
                col.when(!pty_refs.is_empty(), |c| {
                    c.child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(self.tr("报错跳转:", "Refs:")),
                            )
                            .children(pty_refs.iter().enumerate().map(|(ridx, rf)| {
                                let p = rf.rel_path.clone();
                                let ln = rf.line;
                                Button::new(format!("pty-fref-{ridx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(rf.label.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_file_preview_at_line(p.clone(), ln, cx);
                                    }))
                            })),
                    )
                })
            })
            .when(self.terminal_ui.pty_snippets_open && !show_logs, |col| {
                let sq = self
                    .terminal_ui
                    .pty_snippet_filter_input
                    .as_ref()
                    .map(|i| i.read(cx).value().to_string())
                    .unwrap_or_default();
                let pinned: Vec<String> = file_browser::filter_terminal_commands(
                    &self.terminal_ui.pty_snippet_store.pinned,
                    &sq,
                )
                .into_iter()
                .cloned()
                .collect();
                let hist: Vec<String> = file_browser::filter_terminal_commands(
                    &self.terminal_ui.pty_snippet_store.history,
                    &sq,
                )
                .into_iter()
                .take(15)
                .cloned()
                .collect();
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
                                .gap(px(4.))
                                .when_some(self.terminal_ui.pty_snippet_input.as_ref(), |r, inp| {
                                    r.child(div().flex_1().child(Input::new(inp).h(px(24.))))
                                })
                                .child(
                                    Button::new("pty-snip-pin-btn")
                                        .primary()
                                        .xsmall()
                                        .child(self.tr("固定命令", "Pin"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.pin_pty_snippet_action(window, cx);
                                        })),
                                )
                                .when_some(
                                    self.terminal_ui.pty_snippet_filter_input.as_ref(),
                                    |r, inp| {
                                        r.child(div().w(px(140.)).child(Input::new(inp).h(px(24.))))
                                    },
                                ),
                        )
                        .child(
                            div()
                                .id("pty-snippets-scroll")
                                .max_h(px(110.))
                                .overflow_y_scroll()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .children(pinned.into_iter().enumerate().map(|(pidx, cmd)| {
                                    let run_c = cmd.clone();
                                    let del_c = cmd.clone();
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .px(px(4.))
                                        .rounded(px(4.))
                                        .bg(rgba(colors.card_user_bg))
                                        .child(
                                            Button::new(format!("pty-snip-run-{pidx}"))
                                                .ghost()
                                                .xsmall()
                                                .child(format!("★ {cmd}"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.send_pty_snippet_action(run_c.clone(), cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("pty-snip-del-{pidx}"))
                                                .ghost()
                                                .xsmall()
                                                .child("×")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.unpin_pty_snippet_action(
                                                        del_c.clone(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                }))
                                .children(hist.into_iter().enumerate().map(|(hidx, cmd)| {
                                    let run_c = cmd.clone();
                                    Button::new(format!("pty-hist-run-{hidx}"))
                                        .ghost()
                                        .xsmall()
                                        .child(format!("↺ {cmd}"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.send_pty_snippet_action(run_c.clone(), cx);
                                        }))
                                })),
                        ),
                )
            })
            .child(body)
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.terminal_ui.terminal_input)),
                    )
                    .child(
                        action("terminal-run", self.tr("运行", "Run"), Glyph::Play)
                            .disabled(show_logs && self.is_executing)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.run_terminal(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn agent_processes_strip(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let all_procs = self.dev_preview.agent_process_manager.list_processes();
        let running_count = all_procs.iter().filter(|p| p.running).count();
        let visible: Vec<_> = all_procs
            .into_iter()
            .filter(|p| self.dev_preview.agent_proc_show_exited || p.running)
            .take(8)
            .collect();
        if visible.is_empty() && !self.dev_preview.agent_proc_show_exited {
            return div().into_any_element();
        }
        div()
            .p(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.card_bg))
            .v_flex()
            .gap(px(4.))
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(self.ui_text(11.))
                            .font_semibold()
                            .text_color(rgb(colors.text_primary))
                            .child(format!(
                                "{} ({} {} / {})",
                                self.tr("Agent 后台/PTY 进程", "Agent Background / PTY Processes"),
                                running_count,
                                self.tr("运行", "running"),
                                visible.len()
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                Button::new("agent-proc-show-exited")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.dev_preview.agent_proc_show_exited)
                                    .child(self.tr("含已退出", "Show Exited"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dev_preview.agent_proc_show_exited =
                                            !this.dev_preview.agent_proc_show_exited;
                                        this.notify_review(cx);
                                    })),
                            )
                            .when(running_count > 0, |row| {
                                row.child(
                                    Button::new("agent-proc-stop-all")
                                        .danger()
                                        .xsmall()
                                        .child("Stop All")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_all_agent_processes_action(cx);
                                        })),
                                )
                            }),
                    ),
            )
            .children(visible.into_iter().map(|proc| {
                let proc_id = proc.id.clone();
                let expand_id = proc.id.clone();
                let stop_id = proc.id.clone();
                let send_id = proc.id.clone();
                let yes_id = proc.id.clone();
                let copy_out = proc.recent_output.clone();
                let expanded =
                    self.dev_preview.agent_proc_expanded_id.as_deref() == Some(proc.id.as_str());
                let mode_tag = if proc.tty { "TTY" } else { "BG" };
                let status_badge = if proc.running {
                    "RUN".to_string()
                } else {
                    format!("EXIT {}", proc.exit_code.unwrap_or(-1))
                };
                let tail_line = proc
                    .recent_output
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| l.trim().chars().take(72).collect::<String>())
                    .unwrap_or_default();
                let tail_block: String = proc
                    .recent_output
                    .lines()
                    .rev()
                    .take(40)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                div()
                    .v_flex()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .bg(rgba(colors.card_user_bg))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(4.))
                            .child(
                                Button::new(format!("toggle-agent-proc-{proc_id}"))
                                    .ghost()
                                    .xsmall()
                                    .flex_1()
                                    .min_w_0()
                                    .justify_start()
                                    .selected(expanded)
                                    .child(
                                        div()
                                            .v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_medium()
                                                    .text_color(rgb(colors.text_primary))
                                                    .truncate()
                                                    .child(format!(
                                                        "[{mode_tag} · {status_badge}] {} · {}",
                                                        proc.id, proc.command
                                                    )),
                                            )
                                            .when(!tail_line.is_empty() && !expanded, |row| {
                                                row.child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .text_color(rgba(colors.foreground_subtle))
                                                        .truncate()
                                                        .child(tail_line),
                                                )
                                            }),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dev_preview.agent_proc_expanded_id =
                                            if this.dev_preview.agent_proc_expanded_id.as_deref()
                                                == Some(expand_id.as_str())
                                            {
                                                None
                                            } else {
                                                Some(expand_id.clone())
                                            };
                                        this.notify_review(cx);
                                    })),
                            )
                            .when(proc.running, |row| {
                                row.child(
                                    Button::new(format!("stop-agent-proc-{}", proc.id))
                                        .danger()
                                        .xsmall()
                                        .child(self.tr("停止", "Stop"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let pm = this.dev_preview.agent_process_manager.clone();
                                            let id = stop_id.clone();
                                            let stop_id_notice = stop_id.clone();
                                            let handle = this
                                                .runtime
                                                .spawn(async move { pm.stop_process(&id).await });
                                            cx.spawn(async move |this_weak, cx| {
                                                let _ = handle.await;
                                                let _ = this_weak.update(cx, |this, cx| {
                                                    this.ws_ops.worktree_notice = format!(
                                                        "Stopped agent process {stop_id_notice}"
                                                    );
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        })),
                                )
                            }),
                    )
                    .when(expanded, |card| {
                        card.child(
                            div()
                                .id(format!("agent-proc-out-scroll-{proc_id}"))
                                .max_h(px(140.))
                                .overflow_y_scroll()
                                .p(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(colors.root_bg))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(10.))
                                .child(if tail_block.is_empty() {
                                    "(no output yet)".to_string()
                                } else {
                                    tail_block
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    Button::new(format!("agent-proc-copy-{proc_id}"))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("复制日志", "Copy Log"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                copy_out.clone(),
                                            ));
                                            this.ws_ops.worktree_notice =
                                                "Copied process log".into();
                                            this.notify_review(cx);
                                        })),
                                )
                                .when(proc.running, |r| {
                                    r.when_some(self.dev_preview.inputs.as_ref(), |r, dp_inputs| {
                                        r.child(
                                            div().flex_1().child(
                                                Input::new(&dp_inputs.agent_proc_stdin_input)
                                                    .h(px(24.)),
                                            ),
                                        )
                                    })
                                    .child(
                                        Button::new(format!("agent-proc-yes-{yes_id}"))
                                            .ghost()
                                            .xsmall()
                                            .child("y↵")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.send_agent_process_stdin_action(
                                                    yes_id.clone(),
                                                    Some("y".to_string()),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("agent-proc-send-{send_id}"))
                                            .primary()
                                            .xsmall()
                                            .child(self.tr("发送", "Send"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.send_agent_process_stdin_action(
                                                    send_id.clone(),
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        )
                    })
            }))
            .into_any_element()
    }

    pub(super) fn terminal_status_surface(
        &self,
        colors: &ThemeColors,
        message: impl Into<SharedString>,
    ) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .rounded(px(8.))
            .border_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.root_bg))
            .p_3()
            .text_size(px(13.))
            .text_color(rgba(colors.foreground_subtle))
            .child(message.into())
            .into_any_element()
    }

    pub fn queue_view(
        &self,
        content_width: Pixels,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self
            .task_states
            .get(&self.session.id)
            .cloned()
            .unwrap_or_default();
        if state.queue.is_empty() {
            return div().into_any_element();
        }
        let queue_len = state.queue.len();
        let paused = state.queue_paused;
        let empty = !self
            .session
            .messages
            .iter()
            .any(|m| m.role != pi_agent_core::Role::System);
        let target_width = if empty {
            content_width.min(px(672.))
        } else {
            crate::ui_primitives::conversation_composer_width(content_width)
        };
        queue::wrapper(empty)
            .id("pending-queue")
            .role(Role::Group)
            .aria_label(format!(
                "{} · {queue_len}",
                self.tr("待发送队列", "Queued prompts")
            ))
            .child(
                queue::column(target_width, empty).child(
                    queue::surface(self.ui_text(14.), colors)
                        .when(paused || self.run_error.is_some(), queue::standalone)
                        .when(paused, |surface| {
                            surface.child(
                                queue::paused_banner(colors)
                                    .child(queue::paused_message(
                                        self.tr("队列已暂停", "Queue paused"),
                                    ))
                                    .child(
                                        queue::resume_button(
                                            self.tr("继续", "Resume"),
                                            self.ui_text(14.),
                                            colors,
                                            self.is_executing,
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.resume_queue(cx)),
                                        ),
                                    ),
                            )
                        })
                        .child(
                            queue::items().children(state.queue.into_iter().enumerate().map(
                                |(index, prompt)| {
                                    let full_prompt = prompt.clone();
                                    queue::row(colors)
                                        .child(
                                            queue::prompt_label()
                                                .id(("queue-prompt", index))
                                                .tooltip(move |window, cx| {
                                                    tooltip::Tooltip::new(full_prompt.clone())
                                                        .build(window, cx)
                                                })
                                                .child(prompt),
                                        )
                                        .child(
                                            queue::item_button(
                                                format!("queue-edit-{index}"),
                                                self.tr("编辑", "Edit"),
                                                Glyph::Pencil,
                                                colors,
                                                cx,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    if let Some(text) = this
                                                        .task_states
                                                        .entry(this.session.id.clone())
                                                        .or_default()
                                                        .queue
                                                        .remove(index)
                                                    {
                                                        this.input_state.update(cx, |input, cx| {
                                                            input.set_value(
                                                                text.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                        this.draft_state
                                                            .drafts
                                                            .insert(this.session.id.clone(), text);
                                                        this.persist_active_session();
                                                        this.focus_composer(window, cx);
                                                        cx.notify();
                                                    }
                                                }),
                                            ),
                                        )
                                        .child(
                                            queue::item_button(
                                                format!("queue-remove-{index}"),
                                                self.tr("移除", "Remove"),
                                                Glyph::Trash,
                                                colors,
                                                cx,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    this.task_states
                                                        .entry(this.session.id.clone())
                                                        .or_default()
                                                        .queue
                                                        .remove(index);
                                                    this.persist_active_session();
                                                    cx.notify();
                                                }),
                                            ),
                                        )
                                },
                            )),
                        ),
                ),
            )
            .into_any_element()
    }

    pub fn artifact_pane_view(
        &self,
        colors: &ThemeColors,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(pane) = &self.artifact_pane else {
            return div().into_any_element();
        };

        let title = pane.title.clone();
        let kind = pane.kind.clone();
        let content = pane.content.clone();
        let view_mode = self.artifact_view_mode;
        let mode_label = if view_mode == ArtifactViewMode::Preview {
            self.tr("源码", "Source")
        } else {
            self.tr("预览", "Preview")
        };
        let is_web = matches!(
            kind.to_lowercase().as_str(),
            "html" | "html5" | "canvas" | "svg" | "web"
        );

        let header = div()
            .h_flex()
            .items_center()
            .justify_between()
            .h(px(48.))
            .px_3()
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.root_bg))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(rgba(colors.hover))
                            .text_size(self.ui_text(10.))
                            .font_semibold()
                            .text_color(rgb(colors.link))
                            .child(kind.to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_semibold()
                            .text_color(rgb(colors.text_primary))
                            .child(title.clone()),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("artifact-toggle-mode")
                            .accessibility_label(mode_label)
                            .h(px(26.))
                            .rounded(px(6.))
                            .px_2()
                            .ghost()
                            .child(div().text_size(self.ui_text(11.)).child(mode_label))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.artifact_view_mode = match this.artifact_view_mode {
                                    ArtifactViewMode::Preview => ArtifactViewMode::Code,
                                    ArtifactViewMode::Code => ArtifactViewMode::Preview,
                                };
                                cx.notify();
                            })),
                    )
                    .when(is_web, |actions| {
                        let content_c = content.clone();
                        actions.child(
                            Button::new("artifact-open-web-win")
                                .accessibility_label(self.tr("浏览器预览", "Browser Preview"))
                                .h(px(26.))
                                .rounded(px(6.))
                                .px_2()
                                .ghost()
                                .child(
                                    div()
                                        .text_size(self.ui_text(11.))
                                        .child(self.tr("浏览器预览", "Browser Preview")),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_html_preview(&content_c, window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("artifact-close-btn")
                            .accessibility_label(self.tr("关闭产物预览", "Close artifact preview"))
                            .h(px(26.))
                            .rounded(px(6.))
                            .px_2()
                            .ghost()
                            .child(div().text_size(self.ui_text(12.)).child("✕"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.artifact_visible = false;
                                cx.notify();
                            })),
                    ),
            );

        let body = match view_mode {
            ArtifactViewMode::Preview => {
                #[cfg(feature = "nsh-ui")]
                if kind.eq_ignore_ascii_case("nsh_ui") {
                    let existing_bundle = self
                        .nsh_surfaces
                        .borrow()
                        .sidebar_bundle(&pane.id)
                        .map(str::to_string);
                    let compiled_opt = existing_bundle.or_else(|| {
                        pi_agent_core::tools::nsh_ui::compile_and_verify_nsh_tsx(&content)
                            .ok()
                            .map(|verified| {
                                self.nsh_surfaces
                                    .borrow_mut()
                                    .remember_sidebar_bundle(&pane.id, &verified.compiled_js);
                                verified.compiled_js
                            })
                    });
                    if let Some(compiled_js) = compiled_opt {
                        let surface_key = format!("sidebar:{}", pane.id);
                        let view = self.nsh_surfaces.borrow_mut().get_or_create(
                            &surface_key,
                            &compiled_js,
                            _window,
                            cx,
                        );
                        return div()
                            .size_full()
                            .v_flex()
                            .bg(rgb(colors.panel_bg))
                            .child(header)
                            .child(div().flex_1().min_h_0().child(view))
                            .into_any_element();
                    }
                }
                let content_c = content.clone();
                div()
                    .flex_1()
                    .p_3()
                    .v_flex()
                    .gap_3()
                    .child(
                        div()
                            .w_full()
                            .p_3()
                            .rounded(px(10.))
                            .bg(rgb(colors.card_bg))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(self.ui_text(13.))
                                            .font_semibold()
                                            .text_color(rgb(colors.text_primary))
                                            .child(self.tr("HTML 预览", "HTML Preview")),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgba(colors.accent_green & 0x00ffffff | 0x20000000))
                                            .text_size(self.ui_text(11.))
                                            .text_color(rgb(colors.accent_green))
                                            .child("HTML5"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(12.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(format!(
                                        "{} · {} bytes. {}",
                                        kind.to_uppercase(),
                                        content.len(),
                                        self.tr(
                                            "点击下方按钮，请求在默认浏览器中打开。",
                                            "Use the button below to request opening in the default browser.",
                                        )
                                    )),
                            )
                            .child(
                                Button::new("artifact-launch-btn")
                                    .accessibility_label(
                                        self.tr("在默认浏览器中打开", "Open in Default Browser"),
                                    )
                                    .h(px(30.))
                                    .rounded(px(6.))
                                    .secondary()
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .font_medium()
                                            .child(self.tr("在默认浏览器中打开", "Open in Default Browser")),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_html_preview(&content_c, window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .p_3()
                            .rounded(px(8.))
                            .bg(rgba(colors.inline_code_bg))
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_size(self.ui_text(11.))
                                    .font_family(".AppleSystemUIFontMonospaced")
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(content),
                            ),
                    )
            }
            ArtifactViewMode::Code => {
                let content_c = content.clone();
                let lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
                let line_count = lines.len().max(1);

                div()
                    .flex_1()
                    .v_flex()
                    .bg(rgba(colors.inline_code_bg))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .p_3()
                            .h_flex()
                            .gap(px(12.))
                            .child(div().v_flex().items_end().children((1..=line_count).map(
                                |line_no| {
                                    div()
                                        .text_size(self.ui_text(11.))
                                        .font_family(".AppleSystemUIFontMonospaced")
                                        .text_color(rgba(colors.foreground_subtlest))
                                        .child(format!("{}", line_no))
                                },
                            )))
                            .child(div().flex_1().v_flex().children(lines.into_iter().map(
                                |line| {
                                    let text = if line.is_empty() {
                                        " ".to_string()
                                    } else {
                                        line
                                    };
                                    div()
                                        .text_size(self.ui_text(11.))
                                        .font_family(".AppleSystemUIFontMonospaced")
                                        .text_color(rgb(colors.text_primary))
                                        .child(text)
                                },
                            ))),
                    )
                    .child(
                        div()
                            .p_2()
                            .border_t_1()
                            .border_color(rgba(colors.card_border))
                            .h_flex()
                            .justify_end()
                            .child(
                                Button::new("artifact-copy-all-btn")
                                    .h(px(26.))
                                    .rounded(px(6.))
                                    .px_3()
                                    .secondary()
                                    .child(
                                        div()
                                            .text_size(self.ui_text(11.))
                                            .font_medium()
                                            .child(self.tr("复制代码", "Copy Code")),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            content_c.clone(),
                                        ));
                                        this.status_message = this
                                            .tr("已复制源码到剪贴板", "Source copied to clipboard")
                                            .to_string();
                                        cx.notify();
                                    })),
                            ),
                    )
            }
        };

        div()
            .w_full()
            .h_full()
            .v_flex()
            .bg(rgb(colors.root_bg))
            .child(header)
            .child({
                let ws_key = self.active_workspace_dir().display().to_string();
                let saved_actions = self
                    .preferences
                    .saved_terminal_actions
                    .get(&ws_key)
                    .cloned()
                    .unwrap_or_default();
                div()
                    .v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .children(self.dev_preview.project_tasks.iter().take(6).map(|task| {
                                let cmd = task.command.clone();
                                Button::new(format!("term-proj-task-alt-{}", task.id))
                                    .ghost()
                                    .xsmall()
                                    .tooltip(format!("{} ({})", task.command, task.source))
                                    .child(format!("▷ {}", task.label))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_saved_terminal_action(cmd.clone(), cx);
                                    }))
                            }))
                            .child(
                                Button::new("term-proj-task-refresh-alt")
                                    .ghost()
                                    .xsmall()
                                    .tooltip(self.tr("重新扫描项目任务", "Rescan project tasks"))
                                    .child(self.tr("扫描任务", "Scan"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_project_tasks(cx);
                                    })),
                            )
                            .children(saved_actions.into_iter().map(|act| {
                                let cmd = act.command.clone();
                                let del_id = act.id.clone();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgba(colors.card_border))
                                    .bg(rgba(colors.card_user_bg))
                                    .child(
                                        Button::new(format!("term-act-run-{}", act.id))
                                            .ghost()
                                            .xsmall()
                                            .child(act.label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_saved_terminal_action(cmd.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("term-act-del-{}", act.id))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::X)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.delete_terminal_action(&del_id, cx);
                                            })),
                                    )
                            }))
                            .child(
                                Button::new("term-act-toggle-new")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.terminal_ui.terminal_action_editor_open)
                                    .child(self.tr("+ 快捷命令", "+ Action"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.terminal_ui.terminal_action_editor_open =
                                            !this.terminal_ui.terminal_action_editor_open;
                                        this.notify_terminal(cx);
                                    })),
                            ),
                    )
                    .when(self.terminal_ui.terminal_action_editor_open, |col| {
                        col.child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child(div().w(px(120.)).child(Input::new(
                                    &self.terminal_ui.terminal_action_label_input,
                                )))
                                .child(
                                    div().flex_1().child(Input::new(
                                        &self.terminal_ui.terminal_action_cmd_input,
                                    )),
                                )
                                .child(
                                    Button::new("term-act-save-btn")
                                        .primary()
                                        .xsmall()
                                        .child(self.tr("保存", "Save"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save_terminal_action(window, cx);
                                        })),
                                ),
                        )
                    })
            })
            .child(body)
            .into_any_element()
    }
}
