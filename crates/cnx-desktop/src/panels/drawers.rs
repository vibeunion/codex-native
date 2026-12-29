use super::*;
use gpui_kit::component::scroll::ScrollableElement;

#[inline]
fn hash_pty_tab_id(id: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    h.finish()
}

fn split_axis_micro_icon(horizontal: bool, stroke: gpui::Rgba) -> AnyElement {
    let base = div()
        .size(px(12.))
        .rounded(px(2.5))
        .border_1()
        .border_color(stroke)
        .overflow_hidden();
    if horizontal {
        base.h_flex()
            .items_stretch()
            .child(div().flex_1())
            .child(div().w(px(1.)).h_full().bg(stroke))
            .child(div().flex_1())
            .into_any_element()
    } else {
        base.v_flex()
            .items_stretch()
            .child(div().flex_1())
            .child(div().h(px(1.)).w_full().bg(stroke))
            .child(div().flex_1())
            .into_any_element()
    }
}

impl PiDesktopApp {
    pub fn terminal_drawer(
        &self,
        colors: &ThemeColors,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.terminal_drawer_surface(colors, Some(height), cx)
    }

    pub(crate) fn render_detached_terminal_recall_bar(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id("workspace-terminal-detached-dock-bar")
            .mt(px(6.))
            .h(px(34.))
            .px_3()
            .w_full()
            .flex_shrink_0()
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.card_bg))
            .h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(rgba(colors.foreground_subtle))
                    .child(Icon::new(Glyph::Terminal).size(px(13.)))
                    .child(self.tr(
                        "终端已在独立窗口打开",
                        "Terminal is open in a separate window",
                    )),
            )
            .child(
                Button::new("workbench-dock-back-terminal")
                    .secondary()
                    .xsmall()
                    .child(self.tr("↙ 收回主窗口", "↙ Dock Back"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dock_back_terminal(cx);
                    })),
            )
            .into_any_element()
    }

    pub(crate) fn terminal_drawer_surface(
        &self,
        colors: &ThemeColors,
        fixed_height: Option<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dark = Theme::global(cx).is_dark();
        let sky_hex = if dark { 0x38bdf8 } else { 0x0ea5e9 };
        let windows_logs_only = cfg!(target_os = "windows") && self.pty_manager.tabs.is_empty();
        let show_logs = self.pty_manager.show_agent_logs || windows_logs_only;
        let is_detached = self.terminal_ui.terminal_detached;
        let tools_open = self.terminal_ui.terminal_tools_drawer_open
            || self.overlay_ui.terminal_more_open
            || self.terminal_ui.terminal_broadcast_open
            || self.terminal_ui.pty_snippets_open
            || self.terminal_ui.terminal_action_editor_open;

        let term_raw = self.terminal_ui.terminal_search_input.read(cx).value();
        let term_trimmed = term_raw.trim();
        let term_query = if term_trimmed.is_empty() {
            String::new()
        } else {
            term_trimmed.to_lowercase()
        };

        let mut active_pty_snapshot: Option<(
            u64,
            u64,
            std::sync::Arc<Vec<crate::pty_terminal::CachedPtyLine>>,
        )> = None;
        if !show_logs {
            if let Some(tab) = self.pty_manager.active_tab() {
                let lines = tab.snapshot_styled_lines_cached(dark);
                let tab_hash = hash_pty_tab_id(&tab.id);
                let ver = tab.output_version();
                active_pty_snapshot = Some((tab_hash, ver, lines));
            }
        }

        let active_ws: Option<crate::terminal_split::TerminalWorkspaceTab> = self
            .terminal_ui
            .active_workspace_group_id
            .as_deref()
            .and_then(|gid| {
                self.terminal_ui
                    .terminal_workspaces
                    .iter()
                    .find(|w| w.group_id == gid)
            })
            .or_else(|| self.terminal_ui.terminal_workspaces.first())
            .cloned()
            .or_else(|| {
                self.pty_manager.active_tab().map(|tab| {
                    let fallback_pane = crate::terminal_split::TerminalPaneRuntime {
                        pane_id: "fallback-pane-0".to_string(),
                        pty_tab_id: tab.id.clone(),
                        focus: Some(self.terminal_ui.terminal_pty_focus.clone()),
                        scroll: self.terminal_ui.terminal_pty_scroll.clone(),
                        last_ver: std::rc::Rc::new(std::cell::Cell::new(
                            self.terminal_ui.terminal_last_ver.get(),
                        )),
                        last_dims: std::rc::Rc::new(std::cell::Cell::new((0, 0))),
                    };
                    crate::terminal_split::TerminalWorkspaceTab::new_single(
                        "fallback-ws-0".to_string(),
                        fallback_pane,
                    )
                })
            });

        let body = if show_logs {
            let agent_outputs: Vec<&cnx_runtime::ToolResult> = self
                .session
                .messages
                .iter()
                .filter_map(|message| message.tool_result.as_ref())
                .filter(|tool| tool.name == "bash")
                .collect();
            // Locally executed Logs-mode commands are rendered alongside Agent bash results.
            let outputs: Vec<(String, String, bool)> = agent_outputs
                .iter()
                .map(|tool| {
                    (
                        format!("terminal-{}", tool.tool_call_id),
                        tool.output.clone(),
                        tool.is_error,
                    )
                })
                .chain(
                    self.terminal_ui
                        .log_mode_entries
                        .iter()
                        .map(|entry| (entry.id.clone(), entry.output.clone(), entry.is_error)),
                )
                .collect();
            let state = command_drawer_state(!outputs.is_empty(), self.is_executing);
            match state {
                CommandDrawerState::Empty | CommandDrawerState::Running if outputs.is_empty() => {
                    self.terminal_status_surface(
                        colors,
                        if state == CommandDrawerState::Running {
                            self.tr("正在运行命令…", "Running command…")
                        } else {
                            self.tr(
                                "尚无命令日志。在上方输入命令并回车即可运行，Agent bash 工具输出也会显示在这里。",
                                "No command logs yet. Type a command above and press Enter, or let the Agent run bash tools.",
                            )
                        },
                    )
                }
                _ => div()
                    .id("terminal-output")
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .p_2()
                    .overflow_y_scroll()
                    .track_scroll(&self.terminal_ui.terminal_output_scroll)
                    .children(outputs.into_iter().map(|(id, output, is_error)| {
                        let (border, background, text_color) = if is_error {
                            (
                                colors.card_border,
                                rgba(colors.destructive_surface),
                                rgb(colors.workflow_error),
                            )
                        } else {
                            (
                                colors.card_border,
                                rgb(colors.root_bg),
                                rgb(colors.text_primary),
                            )
                        };
                        div()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(border))
                            .bg(background)
                            .p_2()
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(px(13.))
                                    .line_height(px(19.))
                                    .text_color(text_color)
                                    .child(gpui_kit::base::SelectableText::new(id, output)),
                            )
                    }))
                    .into_any_element(),
            }
        } else if let Some(ws_tab) = active_ws.as_ref() {
            let total_panes = ws_tab.root.pane_count();
            let empty_single_tab = if total_panes == 1 && term_query.is_empty() {
                self.pty_manager
                    .tabs
                    .iter()
                    .find(|t| t.id == ws_tab.focused_pane().pty_tab_id)
                    .filter(|t| !t.has_output())
            } else {
                None
            };
            if let Some(only_tab) = empty_single_tab {
                let focus_handle = ws_tab.focused_pane().focus.clone();
                let gid = ws_tab.group_id.clone();
                let pid = ws_tab.focused_pane().pane_id.clone();
                let tid = only_tab.id.clone();
                let gid_click = gid.clone();
                let pid_click = pid.clone();
                div()
                    .id("terminal-pty-ready-surface")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .v_flex()
                    .p_2()
                    .when_some(focus_handle.as_ref(), |el, fh| el.track_focus(fh))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.focus_terminal_pane_action(
                                &gid_click,
                                &pid_click,
                                Some(window),
                                cx,
                            );
                        }),
                    )
                    .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                        this.handle_terminal_pane_key_down(&gid, &pid, &tid, ev, window, cx);
                    }))
                    .child(self.terminal_status_surface(
                        colors,
                        format!(
                            "{} ({})",
                            if cfg!(target_os = "macos") {
                                self.tr(
                                    "交互式 PTY 终端已就绪，点击此处直接按键（⌘D 左右分屏 / ⇧⌘D 上下分屏）",
                                    "Interactive PTY ready — click to type (⌘D split right / ⇧⌘D split down)"
                                )
                            } else {
                                self.tr(
                                    "交互式 PTY 终端已就绪，点击此处直接按键（Ctrl+D 左右分屏 / Ctrl+Shift+D 上下分屏）",
                                    "Interactive PTY ready — click to type (Ctrl+D split right / Ctrl+Shift+D split down)"
                                )
                            },
                            only_tab.cwd.display()
                        ),
                    ))
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p(px(6.))
                    .child(self.render_terminal_split_node(
                        &ws_tab.group_id,
                        &ws_tab.root,
                        &ws_tab.focused_pane_id,
                        total_panes,
                        &term_query,
                        dark,
                        sky_hex,
                        colors,
                        cx,
                    ))
                    .into_any_element()
            }
        } else {
            div()
                .flex_1()
                .min_h_0()
                .p_2()
                .child(self.terminal_status_surface(
                    colors,
                    if cfg!(unix) {
                        self.tr("点击 + 打开交互式终端", "Click + to open a PTY terminal")
                    } else {
                        self.tr(
                            "Windows 版交互式终端暂未支持。可切换到「日志」查看 Agent 命令输出，或关闭终端面板继续对话。",
                            "Interactive terminal is not available on Windows yet. Switch to Logs to view Agent command output, or close the terminal panel to keep chatting.",
                        )
                    },
                ))
                .into_any_element()
        };

        let shell_short = crate::terminal_split::detect_shell_short_name(None);
        let active_gid = active_ws.as_ref().map(|w| w.group_id.as_str());
        let ws_tabs_for_bar: Vec<crate::terminal_split::TerminalWorkspaceTab> =
            if !self.terminal_ui.terminal_workspaces.is_empty() {
                self.terminal_ui.terminal_workspaces.clone()
            } else {
                active_ws.iter().cloned().collect()
            };
        let ws_count = ws_tabs_for_bar.len();

        let ghost_header = div()
            .id("terminal-ghost-header")
            .h(px(36.))
            .px_3()
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.root_bg))
            .h_flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(5.))
                    .flex_shrink_0()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_semibold()
                            .text_color(rgb(colors.text_primary))
                            .child(if windows_logs_only {
                                self.tr("命令与日志", "Commands & Logs")
                            } else {
                                self.tr("终端", "Terminal")
                            }),
                    )
                    .when(!show_logs, |hdr| {
                        hdr.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(shell_short),
                        )
                    }),
            )
            .when(!show_logs, |hdr| {
                hdr.child(
                    div()
                        .id("terminal-ghost-tab-strip")
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .min_w_0()
                        .overflow_x_hidden()
                        .children(ws_tabs_for_bar.into_iter().enumerate().map(|(idx, ws)| {
                            let gid = ws.group_id.clone();
                            let close_gid = ws.group_id.clone();
                            let selected = active_gid == Some(ws.group_id.as_str());
                            let pane_cnt = ws.root.pane_count();
                            let focused_tab = self
                                .pty_manager
                                .tabs
                                .iter()
                                .find(|t| t.id == ws.focused_pane().pty_tab_id);
                            let (tab_label, tip_text, failed_exit) = if let Some(t) = focused_tab {
                                let cwd_now = t.display_cwd();
                                let cwd_short = cwd_now
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or("");
                                let split_suffix = if pane_cnt > 1 {
                                    format!(" ·{pane_cnt}")
                                } else {
                                    String::new()
                                };
                                let label = if cwd_short.is_empty() {
                                    format!("{}{split_suffix}", t.title)
                                } else {
                                    format!("{cwd_short}{split_suffix}")
                                };
                                let bad = t.last_exit_code().is_some_and(|c| c != 0);
                                (label, cwd_now.display().to_string(), bad)
                            } else {
                                (format!("term-{}", idx + 1), String::new(), false)
                            };
                            let grp_name: SharedString =
                                format!("term-ghost-tab-grp-{}", ws.group_id).into();
                            let grp_hover = grp_name.clone();
                            div()
                                .id(SharedString::from(format!("pty-ws-tab-{}", ws.group_id)))
                                .group(grp_name)
                                .max_w(px(144.))
                                .h(px(26.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .h_flex()
                                .items_center()
                                .gap(px(5.))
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
                                .when(!tip_text.is_empty(), |el| {
                                    el.tooltip(move |window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(tip_text.clone())
                                            .build(window, cx)
                                    })
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_terminal_workspace_tab(&gid, Some(window), cx);
                                }))
                                .when(failed_exit, |el| {
                                    el.child(
                                        div()
                                            .size(px(5.))
                                            .rounded(px(999.))
                                            .flex_shrink_0()
                                            .bg(rgb(colors.workflow_error)),
                                    )
                                })
                                .child(div().flex_1().min_w_0().truncate().child(tab_label))
                                .when(ws_count > 1 || !is_detached, |el| {
                                    el.child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "pty-ws-close-{}",
                                                ws.group_id
                                            )))
                                            .size(px(16.))
                                            .rounded(px(4.))
                                            .flex_shrink_0()
                                            .h_flex()
                                            .items_center()
                                            .justify_center()
                                            .opacity(if selected { 0.8 } else { 0.0 })
                                            .group_hover(grp_hover, |s| s.opacity(1.0))
                                            .hover(|s| s.bg(rgba(colors.hover)))
                                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.close_terminal_workspace_tab(&close_gid, cx);
                                            }))
                                            .child(Icon::new(Glyph::X).size(px(10.5))),
                                    )
                                })
                        }))
                        .child(
                            icon_button(
                                "pty-new-tab",
                                format!(
                                    "{} ({})",
                                    self.tr("新建终端标签", "New terminal tab"),
                                    crate::ui_primitives::shortcut_label("⌘T", "Ctrl+T")
                                ),
                                Glyph::Plus,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.open_new_terminal_workspace_tab(Some(window), cx);
                                },
                            )),
                        ),
                )
            })
            .child(div().flex_1())
            .when(!show_logs, |hdr| {
                let split_h_tip = format!(
                    "{} ({})",
                    self.tr("左右分屏", "Split Right"),
                    crate::ui_primitives::shortcut_label("⌘D", "Ctrl+D")
                );
                let split_v_tip = format!(
                    "{} ({})",
                    self.tr("上下分屏", "Split Down"),
                    crate::ui_primitives::shortcut_label("⇧⌘D", "Ctrl+Shift+D")
                );
                hdr.child(
                    div()
                        .id("pty-split-horiz-btn")
                        .size(px(24.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .h_flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(rgba(colors.hover)))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(split_h_tip.clone())
                                .build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.split_focused_terminal_pane(
                                crate::terminal_split::SplitAxis::Horizontal,
                                Some(window),
                                cx,
                            );
                        }))
                        .child(split_axis_micro_icon(true, rgba(colors.foreground_subtle))),
                )
                .child(
                    div()
                        .id("pty-split-vert-btn")
                        .size(px(24.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .h_flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(rgba(colors.hover)))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(split_v_tip.clone())
                                .build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.split_focused_terminal_pane(
                                crate::terminal_split::SplitAxis::Vertical,
                                Some(window),
                                cx,
                            );
                        }))
                        .child(split_axis_micro_icon(false, rgba(colors.foreground_subtle))),
                )
                .child(
                    Button::new("pty-ask-ai-btn")
                        .ghost()
                        .xsmall()
                        .disabled(self.is_executing)
                        .child(self.tr("AI 修报错", "Fix"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ask_ai_to_fix_terminal_output(cx);
                        })),
                )
                .child(
                    Button::new("pty-tools-drawer-btn")
                        .ghost()
                        .xsmall()
                        .selected(self.terminal_ui.terminal_tools_drawer_open)
                        .icon(Glyph::SlidersHorizontal)
                        .tooltip(self.tr(
                            "展开快捷命令、搜索、广播与命令库",
                            "Toggle command input, search, tasks & snippets",
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this.terminal_ui.terminal_tools_drawer_open;
                            this.terminal_ui.terminal_tools_drawer_open = next;
                            if !next {
                                this.overlay_ui.terminal_more_open = false;
                                this.terminal_ui.terminal_broadcast_open = false;
                                this.terminal_ui.pty_snippets_open = false;
                                this.terminal_ui.terminal_action_editor_open = false;
                            }
                            this.notify_terminal(cx);
                        })),
                )
            })
            .when(!windows_logs_only, |hdr| {
                hdr.child(
                    Button::new("terminal-mode-toggle")
                        .ghost()
                        .xsmall()
                        .selected(show_logs)
                        .child(if show_logs {
                            self.tr("PTY", "PTY")
                        } else {
                            self.tr("日志", "Logs")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pty_manager.show_agent_logs = !this.pty_manager.show_agent_logs;
                            if !this.pty_manager.show_agent_logs {
                                let cwd = this.active_workspace_dir();
                                let _ = this.pty_manager.ensure_tab(&cwd);
                                this.sync_terminal_workspaces(cx);
                                this.start_pty_poller(cx);
                            }
                            this.notify_terminal(cx);
                        })),
                )
            })
            .when(!is_detached, |hdr| {
                let confirm_active = self
                    .overlay_ui
                    .terminal_detach_confirm_until
                    .map(|until| std::time::Instant::now() < until)
                    .unwrap_or(false);
                let hdr = if confirm_active {
                    hdr.child(
                        Button::new("terminal-detach-confirm")
                            .secondary()
                            .xsmall()
                            .child(self.tr("确认独立窗口 ↗", "Confirm Popout ↗"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlay_ui.terminal_detach_confirm_until = None;
                                this.detach_terminal_to_window(cx);
                            })),
                    )
                } else {
                    hdr.child(
                        icon_button(
                            "terminal-detach-window",
                            self.tr(
                                "独立窗口打开（再次点击确认）",
                                "Open in separate window (click again to confirm)",
                            ),
                            Glyph::ExternalLink,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overlay_ui.terminal_detach_confirm_until =
                                Some(std::time::Instant::now() + std::time::Duration::from_secs(4));
                            this.notify_terminal(cx);
                            cx.notify();
                        })),
                    )
                };
                hdr.child(div().w(px(4.))).child(
                    icon_button("terminal-close", self.tr("关闭", "Close"), Glyph::X).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.overlay_ui.terminal_detach_confirm_until = None;
                            this.toggle_terminal(cx);
                        }),
                    ),
                )
            });

        let root = div()
            .w_full()
            .overflow_hidden()
            .bg(rgb(colors.root_bg))
            .v_flex();
        let root = if let Some(h) = fixed_height {
            root.h(h).flex_shrink_0()
        } else {
            root.flex_1().min_h_0().h_full()
        };

        root.child(ghost_header)
            .when_some(
                (!show_logs)
                    .then(|| self.terminal_ui.terminal_notice.clone())
                    .flatten(),
                |col, notice| {
                    col.child(
                        div()
                            .id("terminal-inline-notice")
                            .mx_3()
                            .mt_1()
                            .px_2p5()
                            .py(px(5.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .bg(rgba(colors.card_user_bg))
                            .text_size(px(11.5))
                            .text_color(rgba(colors.foreground_subtle))
                            .child(notice),
                    )
                },
            )
            .when_some(
                (!show_logs)
                    .then(|| {
                        self.pty_manager
                            .active_tab()
                            .and_then(|t| t.active_detected_preview_url().map(|u| (t.id.clone(), u)))
                    })
                    .flatten(),
                |col, (tab_id, detected_url)| {
                    let open_url = detected_url.clone();
                    let tab_dismiss = tab_id;
                    col.child(
                        div()
                            .id("pty-detected-port-preview-pill")
                            .mx_3()
                            .mt_1()
                            .px_2p5()
                            .py(px(2.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .bg(rgba(colors.card_user_bg))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(rgb(colors.text_primary))
                                    .child(if self.language == Language::Chinese {
                                        format!("监听中：{detected_url}")
                                    } else {
                                        format!("Listening: {detected_url}")
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_0p5()
                                    .child(
                                        Button::new("pty-open-detected-preview-btn")
                                            .secondary()
                                            .xsmall()
                                            .tooltip(format!(
                                                "{}: {detected_url}",
                                                self.tr("打开内置实时预览", "Open in live preview")
                                            ))
                                            .child(self.tr("预览 ↗", "Preview ↗"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.record_browser_url_history(&open_url);
                                                let _ = this
                                                    .native_ui
                                                    .browser_canvas
                                                    .open_or_navigate(&open_url, false);
                                                this.review_ui.review_visible = true;
                                                this.notify_review(cx);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("pty-dismiss-detected-preview-btn")
                                            .ghost()
                                            .xsmall()
                                            .child("×")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(t) = this
                                                    .pty_manager
                                                    .tabs
                                                    .iter()
                                                    .find(|t| t.id == tab_dismiss)
                                                {
                                                    t.dismiss_detected_preview_url();
                                                }
                                                this.notify_terminal(cx);
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when_some(
                (!show_logs)
                    .then(|| {
                        self.pty_manager
                            .active_tab()
                            .and_then(|t| t.active_failure_banner().map(|(code, cmd)| (t.id.clone(), code, cmd)))
                    })
                    .flatten(),
                |col, (tab_id, exit_code, last_cmd)| {
                    let tab_id_fix = tab_id.clone();
                    let tab_id_dismiss = tab_id;
                    let summary = match last_cmd {
                        Some(cmd) => {
                            if self.language == Language::Chinese {
                                format!("命令 `{cmd}` 退出码 {exit_code}")
                            } else {
                                format!("Command `{cmd}` exited with {exit_code}")
                            }
                        }
                        None => {
                            if self.language == Language::Chinese {
                                format!("终端最近命令退出码 {exit_code}")
                            } else {
                                format!("Last command exited with {exit_code}")
                            }
                        }
                    };
                    col.child(
                        div()
                            .id("pty-nonzero-exit-triage-banner")
                            .mx_3()
                            .mt_1()
                            .px_3()
                            .py(px(5.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(colors.workflow_error))
                            .bg(rgba(colors.destructive_surface))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgb(colors.workflow_error))
                                    .child(summary),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("pty-nonzero-diagnose-btn")
                                            .primary()
                                            .xsmall()
                                            .child(self.tr("一键交给智能体排障", "Diagnose with Agent"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let dispatched = this.with_terminal_host(
                                                    Some(window),
                                                    cx,
                                                    |_, pty_mgr, host| {
                                                        cnx_desktop_terminal::dispatch_nonzero_exit_triage(
                                                            pty_mgr,
                                                            &tab_id_fix,
                                                            80,
                                                            host,
                                                        )
                                                    },
                                                );
                                                if dispatched {
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new("pty-nonzero-dismiss-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("忽略", "Dismiss"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(t) = this
                                                    .pty_manager
                                                    .tabs
                                                    .iter()
                                                    .find(|t| t.id == tab_id_dismiss)
                                                {
                                                    t.dismiss_failure_banner();
                                                }
                                                this.notify_terminal(cx);
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when(tools_open && !show_logs, |col| {
                col.child(self.render_terminal_tools_drawer(colors, cx))
            })
            .when_some(
                (!show_logs)
                    .then(|| {
                        active_pty_snapshot.as_ref().and_then(|(_, _, lns)| {
                            self.render_pty_smart_triage_bar(lns, colors, cx)
                        })
                    })
                    .flatten(),
                |col, bar| col.child(div().px_3().pt_1().child(bar)),
            )
            .when(!show_logs, |col| {
                self.append_pty_extracted_file_refs(col, active_pty_snapshot, colors, cx)
            })
            .child(body)
            .when(
                show_logs || self.terminal_ui.terminal_tools_drawer_open,
                |col| {
                    col.child(
                        div()
                            .px_3()
                            .py_1p5()
                            .border_t_1()
                            .border_color(rgba(colors.card_border))
                            .h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.terminal_ui.terminal_input).h(px(26.))),
                            )
                            .child(
                                action("terminal-run", self.tr("运行", "Run"), Glyph::Play)
                                    .disabled(show_logs && self.is_executing)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run_terminal(window, cx)
                                    })),
                            ),
                    )
                },
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_terminal_split_node(
        &self,
        group_id: &str,
        node: &crate::terminal_split::TerminalSplitNode,
        focused_pane_id: &str,
        total_panes: usize,
        term_query: &str,
        dark: bool,
        sky_hex: u32,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            crate::terminal_split::TerminalSplitNode::Pane(pane) => self
                .render_single_terminal_pane(
                    group_id,
                    pane,
                    focused_pane_id == pane.pane_id,
                    total_panes,
                    term_query,
                    dark,
                    sky_hex,
                    colors,
                    cx,
                ),
            crate::terminal_split::TerminalSplitNode::Split {
                split_id,
                axis,
                ratio,
                first,
                second,
                container_span_px,
            } => {
                let first_el = self.render_terminal_split_node(
                    group_id,
                    first,
                    focused_pane_id,
                    total_panes,
                    term_query,
                    dark,
                    sky_hex,
                    colors,
                    cx,
                );
                let second_el = self.render_terminal_split_node(
                    group_id,
                    second,
                    focused_pane_id,
                    total_panes,
                    term_query,
                    dark,
                    sky_hex,
                    colors,
                    cx,
                );
                let splitter = self.render_terminal_pane_splitter(
                    group_id,
                    split_id,
                    *axis,
                    *ratio,
                    container_span_px.clone(),
                    sky_hex,
                    cx,
                );
                let span_cell = container_span_px.clone();
                let split_axis = *axis;
                let measure_canvas = gpui::canvas(
                    move |bounds, _window, _cx| {
                        let span = match split_axis {
                            crate::terminal_split::SplitAxis::Horizontal => {
                                f32::from(bounds.size.width)
                            }
                            crate::terminal_split::SplitAxis::Vertical => {
                                f32::from(bounds.size.height)
                            }
                        };
                        if span > 40.0 {
                            span_cell.set(span);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
                .size_full();

                let clamped_ratio = ratio.clamp(
                    crate::terminal_split::MIN_SPLIT_RATIO,
                    crate::terminal_split::MAX_SPLIT_RATIO,
                );
                match axis {
                    crate::terminal_split::SplitAxis::Horizontal => div()
                        .relative()
                        .h_flex()
                        .items_stretch()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .size_full()
                        .child(measure_canvas)
                        .child(
                            div()
                                .w(gpui::relative(clamped_ratio))
                                .h_full()
                                .min_w(px(72.))
                                .min_h_0()
                                .flex_shrink_0()
                                .v_flex()
                                .child(first_el),
                        )
                        .child(splitter)
                        .child(
                            div()
                                .flex_1()
                                .h_full()
                                .min_w(px(72.))
                                .min_h_0()
                                .v_flex()
                                .child(second_el),
                        )
                        .into_any_element(),
                    crate::terminal_split::SplitAxis::Vertical => div()
                        .relative()
                        .v_flex()
                        .items_stretch()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .size_full()
                        .child(measure_canvas)
                        .child(
                            div()
                                .h(gpui::relative(clamped_ratio))
                                .w_full()
                                .min_h(px(56.))
                                .min_w_0()
                                .flex_shrink_0()
                                .v_flex()
                                .child(first_el),
                        )
                        .child(splitter)
                        .child(
                            div()
                                .flex_1()
                                .w_full()
                                .min_h(px(56.))
                                .min_w_0()
                                .v_flex()
                                .child(second_el),
                        )
                        .into_any_element(),
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_terminal_pane_splitter(
        &self,
        group_id: &str,
        split_id: &str,
        axis: crate::terminal_split::SplitAxis,
        current_ratio: f32,
        container_span_px: std::rc::Rc<std::cell::Cell<f32>>,
        sky_hex: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = matches!(
            &self.overlay_ui.active_splitter_drag,
            Some(crate::ui_state::SplitterDragKind::TerminalPane {
                split_id: active_sid,
                ..
            }) if active_sid == split_id
        );
        let gid = group_id.to_string();
        let sid = split_id.to_string();
        let grp_name: SharedString = format!("term-pane-split-grp-{split_id}").into();
        let grp_hover = grp_name.clone();
        let sky = rgb(sky_hex);

        let base = div()
            .id(SharedString::from(format!("term-pane-split-{split_id}")))
            .group(grp_name)
            .flex_shrink_0()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                    if event.click_count >= 2 {
                        if let Some(ws) = this
                            .terminal_ui
                            .terminal_workspaces
                            .iter_mut()
                            .find(|w| w.group_id == gid)
                        {
                            ws.root.set_split_ratio(&sid, 0.5);
                        }
                        this.overlay_ui.active_splitter_drag = None;
                        this.schedule_save(cx);
                        this.notify_terminal(cx);
                        return;
                    }
                    let start_pos = match axis {
                        crate::terminal_split::SplitAxis::Horizontal => f32::from(event.position.x),
                        crate::terminal_split::SplitAxis::Vertical => f32::from(event.position.y),
                    };
                    this.overlay_ui.active_splitter_drag =
                        Some(crate::ui_state::SplitterDragKind::TerminalPane {
                            group_id: gid.clone(),
                            split_id: sid.clone(),
                            axis,
                            start_pos,
                            span_px: container_span_px.get().max(120.0),
                            start_ratio: current_ratio,
                        });
                    this.notify_terminal(cx);
                }),
            );

        match axis {
            crate::terminal_split::SplitAxis::Horizontal => base
                .w(px(4.))
                .h_full()
                .cursor_col_resize()
                .h_flex()
                .items_stretch()
                .justify_center()
                .child(
                    div()
                        .w(px(2.))
                        .my(px(8.))
                        .rounded(px(999.))
                        .bg(sky)
                        .opacity(if active { 1.0 } else { 0.0 })
                        .group_hover(grp_hover, |s| s.opacity(1.0)),
                )
                .into_any_element(),
            crate::terminal_split::SplitAxis::Vertical => base
                .h(px(4.))
                .w_full()
                .cursor_row_resize()
                .v_flex()
                .items_stretch()
                .justify_center()
                .child(
                    div()
                        .h(px(2.))
                        .mx(px(8.))
                        .rounded(px(999.))
                        .bg(sky)
                        .opacity(if active { 1.0 } else { 0.0 })
                        .group_hover(grp_hover, |s| s.opacity(1.0)),
                )
                .into_any_element(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_single_terminal_pane(
        &self,
        group_id: &str,
        pane: &crate::terminal_split::TerminalPaneRuntime,
        is_focused: bool,
        total_panes: usize,
        term_query: &str,
        dark: bool,
        sky_hex: u32,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tab) = self
            .pty_manager
            .tabs
            .iter()
            .find(|t| t.id == pane.pty_tab_id)
        else {
            return div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .rounded(px(8.))
                .border_1()
                .border_color(rgba(colors.card_border))
                .into_any_element();
        };

        let lines = tab.snapshot_styled_lines_cached(dark);
        let tab_hash = hash_pty_tab_id(&tab.id);
        let ver = tab.output_version();

        let matched_indices: Option<std::sync::Arc<Vec<usize>>> = if term_query.is_empty() {
            None
        } else {
            let cached = self
                .caches
                .terminal_search_cache
                .borrow()
                .as_ref()
                .and_then(|(th, cached_ver, q, idxs)| {
                    (*th == tab_hash && *cached_ver == ver && q == term_query)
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
                            cnx_protocol::util::contains_ignore_case(&l.text, term_query)
                                .then_some(i)
                        })
                        .collect(),
                );
                *self.caches.terminal_search_cache.borrow_mut() = Some((
                    tab_hash,
                    ver,
                    term_query.to_string(),
                    std::sync::Arc::clone(&built),
                ));
                Some(built)
            }
        };

        if term_query.is_empty() && pane.last_ver.get() != (tab_hash, ver) {
            let (prev_hash, _) = pane.last_ver.get();
            pane.last_ver.set((tab_hash, ver));
            let scrolled_up_in_same_tab = prev_hash == tab_hash && {
                let st = pane.scroll.0.borrow();
                let off_y = f32::from(st.base_handle.offset().y);
                let max_y = f32::from(st.base_handle.max_offset().y);
                max_y > 24.0 && (off_y + max_y) > 28.0
            };
            if !scrolled_up_in_same_tab {
                pane.scroll.scroll_to_bottom();
            }
        }

        let term_px = self.terminal_text_px();
        let term_font_f32 = f32::from(term_px);
        let term_char_w = term_font_f32 * 0.60;
        let term_row_h = (term_font_f32 * 1.38).round();

        // Dynamic TIOCSWINSZ resize probe measured from live GPUI pane pixel bounds
        let dims_cell = pane.last_dims.clone();
        let resize_tab_id = tab.id.clone();
        let app_resize = cx.entity().downgrade();
        let resize_probe = gpui::canvas(
            move |bounds, _window, cx| {
                let (rows, cols) = crate::terminal_split::compute_pty_grid_dims(
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height),
                    16.0,
                    16.0,
                    term_char_w,
                    term_row_h,
                );
                if dims_cell.get() != (rows, cols) {
                    dims_cell.set((rows, cols));
                    if let Some(app_ent) = app_resize.upgrade() {
                        if let Some(t) = app_ent
                            .read(cx)
                            .pty_manager
                            .tabs
                            .iter()
                            .find(|t| t.id == resize_tab_id)
                        {
                            let _ = t.resize(rows, cols);
                        }
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full();

        let count = matched_indices.as_ref().map_or(lines.len(), |v| v.len());
        let app_list = cx.entity();
        let pane_elem_id: SharedString = format!("pty-pane-list-{}", pane.pane_id).into();
        let pane_id_for_row = pane.pane_id.clone();
        let text_primary = colors.text_primary;
        let mono_font = cx.theme().mono_font_family.clone();

        let list_el = gpui::uniform_list(pane_elem_id, count, move |range, _window, _cx| {
            range
                .map(|pos| {
                    let lidx = matched_indices.as_ref().map_or(pos, |idxs| idxs[pos]);
                    let line = &lines[lidx];
                    let app_jump = app_list.clone();
                    div()
                        .h(px(term_row_h))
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
                                        .with_highlights(line.highlights.iter().cloned()),
                                ),
                        )
                        .when_some(line.file_ref.clone(), |row, (fpath, fline)| {
                            row.child(
                                Button::new(format!("{pane_id_for_row}-jump-{lidx}"))
                                    .ghost()
                                    .xsmall()
                                    .child(format!("↗ :{fline}"))
                                    .on_click(move |_, _, cx| {
                                        app_jump.update(cx, |this, cx| {
                                            this.with_terminal_host(None, cx, |_, _, host| {
                                                cnx_desktop_terminal::dispatch_compiler_file_jump(
                                                    fpath.clone(),
                                                    fline,
                                                    host,
                                                );
                                            });
                                        });
                                    }),
                            )
                        })
                        .when_some(line.url_ref.clone(), |row, url| {
                            row.child(
                                Button::new(format!("{pane_id_for_row}-url-{lidx}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(Glyph::ExternalLink)
                                    .on_click(move |_, _, _| {
                                        let _ = crate::open_external::open_external_url(&url);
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
        .size_full()
        .p_2()
        .font_family(mono_font)
        .text_size(term_px)
        .line_height(px(term_row_h))
        .track_scroll(&pane.scroll);

        let border_col: gpui::Hsla = if total_panes > 1 && is_focused {
            gpui::Hsla::from(rgb(sky_hex)).opacity(0.65)
        } else {
            rgba(colors.card_border).into()
        };
        let focus_handle = pane.focus.clone();
        let gid_key = group_id.to_string();
        let pid_key = pane.pane_id.clone();
        let tid_key = pane.pty_tab_id.clone();
        let gid_click = gid_key.clone();
        let pid_click = pid_key.clone();
        let gid_close = gid_key.clone();
        let pid_close = pid_key.clone();
        let pane_grp: SharedString = format!("pty-pane-grp-{}", pane.pane_id).into();
        let pane_grp_hover = pane_grp.clone();
        let scroll_for_bar = pane.scroll.clone();

        div()
            .id(SharedString::from(format!("pty-pane-box-{}", pane.pane_id)))
            .group(pane_grp)
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .rounded(px(8.))
            .border_1()
            .border_color(border_col)
            .bg(rgb(colors.root_bg))
            .overflow_hidden()
            .v_flex()
            .when_some(focus_handle.as_ref(), |el, fh| el.track_focus(fh))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.focus_terminal_pane_action(&gid_click, &pid_click, Some(window), cx);
                }),
            )
            .on_key_down(
                cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                    this.handle_terminal_pane_key_down(
                        &gid_key, &pid_key, &tid_key, ev, window, cx,
                    );
                }),
            )
            .child(resize_probe)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .size_full()
                    .v_flex()
                    .child(list_el)
                    .vertical_scrollbar(&scroll_for_bar),
            )
            .when(total_panes > 1, |box_el| {
                let cwd_hint = tab
                    .display_cwd()
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                box_el.child(
                    div()
                        .absolute()
                        .top(px(4.))
                        .right(px(6.))
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(5.))
                        .bg(rgba(colors.card_user_bg))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .opacity(if is_focused { 0.85 } else { 0.0 })
                        .group_hover(pane_grp_hover, |s| s.opacity(1.0))
                        .when(!cwd_hint.is_empty(), |pill| {
                            pill.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .max_w(px(90.))
                                    .truncate()
                                    .child(cwd_hint),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "pty-pane-close-{}",
                                    pane.pane_id
                                )))
                                .size(px(15.))
                                .rounded(px(4.))
                                .cursor_pointer()
                                .h_flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(rgba(colors.hover)))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.close_terminal_pane_action(&gid_close, &pid_close, cx);
                                }))
                                .child(Icon::new(Glyph::X).size(px(10.))),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_terminal_tools_drawer(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ws_key = self.active_workspace_dir().display().to_string();
        let saved_actions = self
            .preferences
            .saved_terminal_actions
            .get(&ws_key)
            .cloned()
            .unwrap_or_default();

        div()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(rgba(colors.card_border))
            .bg(rgb(colors.card_bg))
            .v_flex()
            .gap(px(5.))
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .w(px(150.))
                            .child(Input::new(&self.terminal_ui.terminal_search_input).h(px(24.))),
                    )
                    .child(
                        Button::new("pty-copy")
                            .ghost()
                            .xsmall()
                            .child(self.tr("复制", "Copy"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(tab) = this.pty_manager.active_tab() {
                                    let text = tab.tail_plain_text(200);
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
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
                        Button::new("pty-dup-tab")
                            .ghost()
                            .xsmall()
                            .child(self.tr("克隆标签", "Clone"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.duplicate_active_terminal_tab_action(cx);
                                this.sync_terminal_workspaces(cx);
                            })),
                    )
                    .child(
                        Button::new("pty-restart-tab")
                            .ghost()
                            .xsmall()
                            .child(self.tr("重启 Shell", "Restart"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.restart_active_terminal_tab_action(cx);
                            })),
                    )
                    .child(
                        Button::new("pty-sync-cwd")
                            .ghost()
                            .xsmall()
                            .child("Sync CWD")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sync_active_terminal_cwd_action(cx);
                            })),
                    )
                    .child(
                        Button::new("term-export-log")
                            .ghost()
                            .xsmall()
                            .child(self.tr("导出日志", "Export Log"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export_active_terminal_log_action(cx);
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
                    ),
            )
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
                        .child(
                            div()
                                .w(px(120.))
                                .child(Input::new(&self.terminal_ui.terminal_action_label_input)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&self.terminal_ui.terminal_action_cmd_input)),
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
            .child(self.agent_processes_strip(colors, cx))
            .when(self.terminal_ui.terminal_broadcast_open, |col| {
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
            })
            .when(self.terminal_ui.pty_snippets_open, |col| {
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
                        .bg(rgb(colors.root_bg))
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
            .into_any_element()
    }

    fn append_pty_extracted_file_refs(
        &self,
        col: gpui::Div,
        active_pty_snapshot: Option<(
            u64,
            u64,
            std::sync::Arc<Vec<crate::pty_terminal::CachedPtyLine>>,
        )>,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ws = self.active_workspace_dir();
        let pty_refs: std::sync::Arc<Vec<file_browser::ExtractedFileRef>> =
            if let Some((tab_hash, ver, lines)) = active_pty_snapshot {
                let cached_exact = self.caches.pty_file_refs_cache.borrow().as_ref().and_then(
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
                            (*ch == tab_hash && cws == &ws).then(|| std::sync::Arc::clone(refs))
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
                                if this.caches.pty_file_refs_inflight.get() == Some((tab_hash, ver))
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
                                    *this.caches.pty_file_refs_cache.borrow_mut() =
                                        Some((tab_hash, ver, ws, std::sync::Arc::new(refs)));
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
                    .px_3()
                    .pt_1()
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
                                this.with_terminal_host(None, cx, |_, _, host| {
                                    cnx_desktop_terminal::dispatch_compiler_file_jump(
                                        p.clone(),
                                        ln,
                                        host,
                                    );
                                });
                            }))
                    })),
            )
        })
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
            .any(|m| m.role != cnx_runtime::Role::System);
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

    #[allow(dead_code)]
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
                        cnx_runtime::tools::nsh_ui::compile_and_verify_nsh_tsx(&content)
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
                if !is_web {
                    div().flex_1().min_h_0().p_3().v_flex().child(
                        self.render_pure_gpui_structured_inspector_card(
                            pane,
                            self.language == Language::Chinese,
                            cx,
                        ),
                    )
                } else {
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
                                                .bg(rgba(
                                                    colors.accent_green & 0x00ffffff | 0x20000000,
                                                ))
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
                                        .accessibility_label(self.tr(
                                            "在默认浏览器中打开",
                                            "Open in Default Browser",
                                        ))
                                        .h(px(30.))
                                        .rounded(px(6.))
                                        .secondary()
                                        .child(div().text_size(self.ui_text(12.)).font_medium().child(
                                            self.tr("在默认浏览器中打开", "Open in Default Browser"),
                                        ))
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
