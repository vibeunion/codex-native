use super::*;

impl PiDesktopApp {
    pub(super) fn workspace_search_panel(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.ws_ops.ws_search_busy;
        let regex_on = self.ws_ops.ws_search_regex;
        let case_on = self.ws_ops.ws_search_case;
        let hybrid_on = self.ws_ops.ws_search_hybrid;
        let stats_caption = self.ws_ops.ws_index_stats.as_ref().map(|s| {
            if self.language == Language::Chinese {
                format!("索引: {} 文件 / {} 分块", s.files_scanned, s.total_chunks)
            } else {
                format!(
                    "Index: {} files / {} chunks",
                    s.files_scanned, s.total_chunks
                )
            }
        });
        div()
            .id("ws-search-panel-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.ws_ops.ws_search_query_input)),
                    )
                    .child(
                        Button::new("ws-search-go")
                            .primary()
                            .small()
                            .disabled(busy)
                            .child(self.tr("搜索", "Search"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_workspace_search(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.ws_ops.ws_search_path_input)),
                    )
                    .child(
                        Button::new("ws-search-hybrid")
                            .ghost()
                            .xsmall()
                            .selected(hybrid_on)
                            .child(self.tr("混合索引", "Hybrid FTS5"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_ws_search_hybrid(cx);
                            })),
                    )
                    .child(
                        Button::new("ws-search-reindex")
                            .ghost()
                            .xsmall()
                            .disabled(busy)
                            .child(self.tr("重建索引", "Reindex"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reindex_workspace_action(cx);
                            })),
                    )
                    .child(
                        Button::new("ws-search-regex")
                            .ghost()
                            .xsmall()
                            .selected(regex_on)
                            .child(".*")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_ws_search_regex(cx);
                            })),
                    )
                    .child(
                        Button::new("ws-search-case")
                            .ghost()
                            .xsmall()
                            .selected(case_on)
                            .child("Aa")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_ws_search_case(cx);
                            })),
                    )
                    .child(
                        Button::new("ws-replace-toggle")
                            .ghost()
                            .xsmall()
                            .selected(self.ws_ops.ws_replace_open)
                            .child(self.tr("替换", "Replace"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ws_ops.ws_replace_open = !this.ws_ops.ws_replace_open;
                                this.notify_review(cx);
                            })),
                    )
                    .child(
                        Button::new("ws-todos-toggle")
                            .ghost()
                            .xsmall()
                            .selected(self.dev_tools.ws_todos_open)
                            .child("TODOs")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dev_tools.ws_todos_open = !this.dev_tools.ws_todos_open;
                                if this.dev_tools.ws_todos_open
                                    && this.dev_tools.ws_todos_report.is_none()
                                {
                                    this.scan_workspace_todos_action(cx);
                                } else {
                                    this.notify_review(cx);
                                }
                            })),
                    ),
            )
            .when(self.dev_tools.ws_todos_open, |col| {
                col.child(
                    div()
                        .v_flex()
                        .gap(px(4.))
                        .p_2()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .child(div().h_flex().gap(px(3.)).children(
                                    ["ALL", "FIXME", "TODO", "HACK", "BUG"].into_iter().map(
                                        |tag| {
                                            Button::new(format!("ws-todo-flt-{tag}"))
                                                .ghost()
                                                .xsmall()
                                                .selected(self.dev_tools.ws_todos_filter == tag)
                                                .child(tag)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.dev_tools.ws_todos_filter =
                                                        tag.to_string();
                                                    this.notify_review(cx);
                                                }))
                                        },
                                    ),
                                ))
                                .child(
                                    Button::new("ws-todo-scan-btn")
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.dev_tools.ws_todos_busy)
                                        .child(self.tr("重扫", "Scan"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.scan_workspace_todos_action(cx);
                                        })),
                                ),
                        )
                        .when_some(self.dev_tools.ws_todos_report.as_ref(), |box_el, rep| {
                            let items: Vec<_> = rep
                                .items
                                .iter()
                                .filter(|i| {
                                    self.dev_tools.ws_todos_filter == "ALL"
                                        || i.tag == self.dev_tools.ws_todos_filter
                                })
                                .take(40)
                                .cloned()
                                .collect();
                            box_el.child(
                                div()
                                    .id("ws-todos-scroll")
                                    .max_h(px(160.))
                                    .overflow_y_scroll()
                                    .v_flex()
                                    .gap(px(3.))
                                    .children(items.into_iter().enumerate().map(|(idx, item)| {
                                        let open_rel = item.rel_path.clone();
                                        let open_ln = item.line;
                                        let ai_item = item.clone();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgba(colors.card_user_bg))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(10.5))
                                                    .child(format!(
                                                        "[{}] {}:{} {}",
                                                        item.tag,
                                                        item.rel_path,
                                                        item.line,
                                                        item.text
                                                    )),
                                            )
                                            .child(
                                                Button::new(format!("ws-todo-open-{idx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(self.tr("打开", "Open"))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.open_file_preview_at_line(
                                                                open_rel.clone(),
                                                                open_ln,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new(format!("ws-todo-fix-{idx}"))
                                                    .secondary()
                                                    .xsmall()
                                                    .disabled(self.is_executing)
                                                    .child("AI")
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.ask_ai_to_fix_todo_action(
                                                                ai_item.clone(),
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                    })),
                            )
                        }),
                )
            })
            .when(self.ws_ops.ws_replace_open, |col| {
                col.child(
                    div()
                        .v_flex()
                        .gap(px(4.))
                        .p_2()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .items_center()
                                .child(
                                    div().flex_1().child(
                                        Input::new(&self.ws_ops.ws_replace_input).h(px(26.)),
                                    ),
                                )
                                .child(
                                    Button::new("ws-replace-preview-btn")
                                        .secondary()
                                        .xsmall()
                                        .disabled(self.ws_ops.ws_replace_busy)
                                        .child(self.tr("预览替换", "Dry-Run"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.preview_workspace_replace_action(cx);
                                        })),
                                )
                                .child(
                                    Button::new("ws-replace-all-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(self.ws_ops.ws_replace_busy)
                                        .child(self.tr("全部替换", "Replace All"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.apply_workspace_replace_action(None, cx);
                                        })),
                                ),
                        )
                        .when_some(self.ws_ops.ws_replace_preview.as_ref(), |box_div, rep| {
                            box_div.child(
                                div()
                                    .id("ws-replace-preview-scroll")
                                    .max_h(px(170.))
                                    .overflow_y_scroll()
                                    .v_flex()
                                    .gap(px(4.))
                                    .children(rep.previews.iter().take(25).map(|p| {
                                        let rel_one = p.rel_path.clone();
                                        div()
                                            .p(px(5.))
                                            .rounded(px(4.))
                                            .bg(rgba(colors.card_user_bg))
                                            .v_flex()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(px(11.))
                                                            .font_medium()
                                                            .text_color(rgb(colors.link))
                                                            .child(format!(
                                                                "{} ({})",
                                                                p.rel_path, p.match_count
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new(format!(
                                                            "ws-rep-one-{}",
                                                            p.rel_path
                                                        ))
                                                        .secondary()
                                                        .xsmall()
                                                        .disabled(self.ws_ops.ws_replace_busy)
                                                        .child(self.tr("应用", "Apply"))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.apply_workspace_replace_action(
                                                                    Some(rel_one.clone()),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                    ),
                                            )
                                            .when(!p.sample_before.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .font_family(
                                                            cx.theme().mono_font_family.clone(),
                                                        )
                                                        .text_size(px(10.))
                                                        .text_color(rgba(colors.foreground_subtle))
                                                        .truncate()
                                                        .child(format!("- {}", p.sample_before)),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(
                                                            cx.theme().mono_font_family.clone(),
                                                        )
                                                        .text_size(px(10.))
                                                        .text_color(rgb(colors.accent_green))
                                                        .truncate()
                                                        .child(format!("+ {}", p.sample_after)),
                                                )
                                            })
                                    })),
                            )
                        }),
                )
            })
            .when_some(stats_caption, |col, cap| {
                col.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgba(colors.foreground_subtlest))
                        .child(cap),
                )
            })
            .when(!self.ws_ops.ws_search_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.ws_ops.ws_search_notice.clone()),
                )
            })
            .when_some(
                self.render_search_extension_facets(colors, cx),
                |col, bar| col.child(bar),
            )
            .when(!self.ws_ops.ws_hybrid_results.is_empty(), |col| {
                col.child(
                    div()
                        .id("ws-hybrid-results-scroll")
                        .v_flex()
                        .max_h(px(220.))
                        .overflow_y_scroll()
                        .children(self.ws_ops.ws_hybrid_results.iter().enumerate().map(
                            |(idx, hit)| {
                                let rel = hit.rel_path.clone();
                                let rel_ide = hit.rel_path.clone();
                                let ln = hit.start_line;
                                let header = if hit.symbol.is_empty() {
                                    format!(
                                        "{}:L{}-{} [{}]",
                                        hit.rel_path, hit.start_line, hit.end_line, hit.source
                                    )
                                } else {
                                    format!(
                                        "{}:L{}-{} ({}) [{}]",
                                        hit.rel_path,
                                        hit.start_line,
                                        hit.end_line,
                                        hit.symbol,
                                        hit.source
                                    )
                                };
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .w_full()
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            Button::new(format!("ws-hyb-{idx}"))
                                                .ghost()
                                                .small()
                                                .w_full()
                                                .justify_start()
                                                .px_2()
                                                .py_1()
                                                .child(
                                                    div()
                                                        .v_flex()
                                                        .w_full()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .font_medium()
                                                                .text_color(rgb(colors.link))
                                                                .truncate()
                                                                .child(header),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .text_color(rgba(
                                                                    colors.foreground_subtle,
                                                                ))
                                                                .truncate()
                                                                .child(
                                                                    hit.snippet
                                                                        .lines()
                                                                        .next()
                                                                        .unwrap_or("")
                                                                        .to_string(),
                                                                ),
                                                        ),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_file_preview_at_line(
                                                        rel.clone(),
                                                        ln,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                    )
                                    .child(
                                        Button::new(format!("ws-hyb-ide-{idx}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::ExternalLink)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_path_line_in_ide(rel_ide.clone(), ln, cx);
                                            })),
                                    )
                            },
                        )),
                )
            })
            .when(!self.ws_ops.ws_search_results.is_empty(), |col| {
                let app_hits = cx.entity();
                let hits_arc = std::sync::Arc::clone(&self.ws_ops.ws_search_results);
                let link_col = colors.link;
                let subtle_col = colors.foreground_subtle;
                col.child(
                    div().flex_1().min_h_0().v_flex().child(
                        gpui::uniform_list(
                            "ws-search-results-list",
                            hits_arc.len(),
                            move |range, _window, _cx| {
                                range
                                    .map(|idx| {
                                        let hit = &hits_arc[idx];
                                        let rel = hit.rel_path.clone();
                                        let rel_ide = hit.rel_path.clone();
                                        let ln = hit.line_number;
                                        let app_open = app_hits.clone();
                                        let app_ide = app_hits.clone();
                                        div()
                                            .h(px(42.))
                                            .h_flex()
                                            .items_center()
                                            .gap(px(2.))
                                            .w_full()
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Button::new(format!("ws-hit-{idx}"))
                                                        .ghost()
                                                        .small()
                                                        .w_full()
                                                        .justify_start()
                                                        .px_2()
                                                        .py_1()
                                                        .child(
                                                            div()
                                                                .v_flex()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.))
                                                                        .font_medium()
                                                                        .text_color(rgb(link_col))
                                                                        .truncate()
                                                                        .child(format!(
                                                                            "{}:L{}",
                                                                            hit.rel_path,
                                                                            hit.line_number
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.))
                                                                        .text_color(rgba(
                                                                            subtle_col,
                                                                        ))
                                                                        .truncate()
                                                                        .child(
                                                                            hit.line_text.clone(),
                                                                        ),
                                                                ),
                                                        )
                                                        .on_click(move |_, _, cx| {
                                                            app_open.update(cx, |this, cx| {
                                                                this.open_file_preview_at_line(
                                                                    rel.clone(),
                                                                    ln,
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                ),
                                            )
                                            .child(
                                                Button::new(format!("ws-hit-ide-{idx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(Glyph::ExternalLink)
                                                    .on_click(move |_, _, cx| {
                                                        app_ide.update(cx, |this, cx| {
                                                            this.open_path_line_in_ide(
                                                                rel_ide.clone(),
                                                                ln,
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                            .into_any_element()
                                    })
                                    .collect::<Vec<_>>()
                            },
                        )
                        .flex_1()
                        .size_full(),
                    ),
                )
            })
            .into_any_element()
    }

    pub(super) fn dev_server_preview_panel(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let snap = self.dev_preview.dev_server.snapshot();
        div()
            .id("dev-server-preview-panel")
            .v_flex()
            .flex_1()
            .min_h_0()
            .p_3()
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
                            .child(self.tr("本地 Dev Server 预览闭环", "Local Dev Server & Preview")),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(if snap.running {
                                rgb(colors.accent_green)
                            } else {
                                rgba(colors.foreground_subtle)
                            })
                            .child(if snap.running {
                                self.tr("运行中", "Running")
                            } else {
                                self.tr("已停止", "Stopped")
                            }),
                    ),
            )
            .when(!self.dev_preview.dev_server_presets.is_empty(), |col| {
                col.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .children(self.dev_preview.dev_server_presets.iter().enumerate().map(|(i, p)| {
                            let cmd = p.command.clone();
                            Button::new(format!("ds-preset-{i}"))
                                .ghost()
                                .xsmall()
                                .child(p.name.clone())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.ensure_dev_preview_inputs(window, cx);
                                    if let Some(dp_inputs) = this.dev_preview.inputs.as_ref() {
                                        dp_inputs
                                            .dev_server_cmd_input
                                            .update(cx, |inp, cx| inp.set_value(cmd.clone(), window, cx));
                                    }
                                    this.start_dev_server_from_input(cx);
                                }))
                        })),
                )
            })
            .child(
                div()
                    .h_flex()
                    .gap(px(4.))
                    .when_some(self.dev_preview.inputs.as_ref(), |row, dp_inputs| {
                        row.child(div().flex_1().child(Input::new(&dp_inputs.dev_server_cmd_input)))
                    })
                    .child(
                        Button::new("ds-start-btn")
                            .primary()
                            .small()
                            .disabled(snap.running)
                            .child(self.tr("启动", "Start"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_dev_server_from_input(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-restart-btn")
                            .secondary()
                            .small()
                            .child(self.tr("重启", "Restart"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.restart_dev_server_action(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-stop-btn")
                            .ghost()
                            .small()
                            .disabled(!snap.running)
                            .child(self.tr("停止", "Stop"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stop_dev_server_action(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .items_center()
                    .when_some(self.dev_preview.inputs.as_ref(), |row, dp_inputs| {
                        row.child(div().flex_1().min_w(px(160.)).child(Input::new(&dp_inputs.preview_url_input).h(px(26.))))
                    })
                    .children(cnx_runtime::PreviewViewport::ALL.into_iter().map(|vp| {
                        let active = self.dev_preview.preview_viewport == vp;
                        Button::new(format!("ds-vp-{}", vp.label()))
                            .ghost()
                            .xsmall()
                            .selected(active)
                            .child(vp.label())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dev_preview.preview_viewport = vp;
                                if this.native_ui.browser_canvas.is_open() {
                                    let (w, h) = vp.dimensions();
                                    let _ = this.native_ui.browser_canvas.set_viewport(w, h);
                                }
                                this.notify_review(cx);
                            }))
                    }))
                    .child(
                        Button::new("ds-cdp-capture-btn")
                            .primary()
                            .xsmall()
                            .disabled(self.dev_preview.preview_cdp_busy)
                            .child(if self.dev_preview.preview_cdp_busy {
                                self.tr("抓取中...", "Capturing...")
                            } else {
                                self.tr("CDP 实时抓屏", "Live CDP Snapshot")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.capture_cdp_preview_action(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-mode-toggle-btn")
                            .secondary()
                            .xsmall()
                            .selected(self.overlay_ui.preview_mode == PreviewInteractionMode::Interact)
                            .child(if self.overlay_ui.preview_mode == PreviewInteractionMode::Interact {
                                self.tr("交互浏览", "Interact")
                            } else {
                                self.tr("打点标注", "Annotate")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlay_ui.preview_mode =
                                    if this.overlay_ui.preview_mode == PreviewInteractionMode::Interact {
                                        PreviewInteractionMode::Annotate
                                    } else {
                                        PreviewInteractionMode::Interact
                                    };
                                let _ = this.native_ui.browser_canvas.set_annotate(
                                    this.overlay_ui.preview_mode == PreviewInteractionMode::Annotate,
                                );
                                this.notify_review(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-browser-canvas-btn")
                            .secondary()
                            .xsmall()
                            .selected(self.native_ui.browser_canvas.is_open())
                            .child(if self.native_ui.browser_canvas.is_open() {
                                self.tr("关闭纯 GPUI 画布", "Close GPUI Browser")
                            } else {
                                self.tr("纯 GPUI 浏览器画布", "Pure-GPUI Browser")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_browser_canvas_action(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-browser-takeover-btn")
                            .secondary()
                            .xsmall()
                            .selected(self.native_ui.browser_canvas.is_takeover_active())
                            .child(if self.native_ui.browser_canvas.is_takeover_active() {
                                self.tr("交还控制 (Return control)", "Return control")
                            } else {
                                self.tr("人工接管 (Take over)", "Take over")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_browser_takeover_action(cx);
                            })),
                    )
                    .when(
                        !self.dev_preview.preview_console_errors.is_empty()
                            || !self.dev_preview.preview_failed_requests.is_empty(),
                        |row| {
                            let err_total = self.dev_preview.preview_console_errors.len()
                                + self.dev_preview.preview_failed_requests.len();
                            row.child(
                                Button::new("ds-preview-runtime-errors-pill")
                                    .secondary()
                                    .xsmall()
                                    .tooltip(self.tr(
                                        "一键将捕获的控制台异常与失败请求发给智能体修复",
                                        "Send captured console & network errors to Agent in 1 click",
                                    ))
                                    .child(
                                        div()
                                            .text_color(rgb(colors.workflow_error))
                                            .child(if self.language == Language::Chinese {
                                                format!("! {err_total} 处运行报错 · 排障")
                                            } else {
                                                format!("! {err_total} Runtime Errors · Fix")
                                            }),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.send_preview_errors_to_ai(window, cx);
                                    })),
                            )
                        },
                    )
                    .child(
                        Button::new("ds-preview-send-ai-btn")
                            .ghost()
                            .xsmall()
                            .child(self.tr("交给 AI", "Send to AI"))
                            .on_click(cx.listener({
                                let title = self.tr("本地预览页面", "Local preview page").to_string();
                                move |this, _, window, cx| {
                                    let url = this.current_preview_target_url(cx);
                                    let context = format!(
                                        "Inspect the local preview page at `{url}` (viewport {:?}) and suggest concrete UI/UX or implementation improvements.",
                                        this.dev_preview.preview_viewport
                                    );
                                    this.append_context_chip(title.clone(), context, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("ds-browser-tools-toggle")
                            .ghost()
                            .xsmall()
                            .selected(self.dev_preview.preview_tools_open)
                            .child(if self.dev_preview.preview_tools_open {
                                self.tr("浏览器工具 ▴", "Browser tools ▴")
                            } else {
                                self.tr("浏览器工具 ▾", "Browser tools ▾")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dev_preview.preview_tools_open =
                                    !this.dev_preview.preview_tools_open;
                                cx.notify();
                            })),
                    )
                    .when(self.dev_preview.preview_tools_open, |row| {
                        row.child(
                            Button::new("ds-auto-live-btn")
                                .ghost()
                                .xsmall()
                                .selected(self.dev_preview.preview_live_auto_refresh)
                                .child(self.tr("实时流", "Auto Live"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_preview_live_auto_refresh(cx);
                                })),
                        )
                        .child(
                            Button::new("ds-browser-dl-dir-btn")
                                .ghost()
                                .xsmall()
                                .child(self.tr("下载目录", "Downloads"))
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.choose_browser_download_dir_action(cx);
                                })),
                        )
                        .child({
                            let site_policy = cnx_runtime::extract_browser_site_origin(
                                &self.current_preview_target_url(cx),
                            )
                            .and_then(|orig| {
                                self.preferences
                                    .browser_site_download_policies
                                    .get(&orig)
                                    .copied()
                            })
                            .unwrap_or(cnx_runtime::BrowserSiteDownloadPolicy::Ask);
                            let (dl_zh, dl_en) = site_policy.label_zh_en();
                            Button::new("ds-browser-site-dl-policy")
                                .ghost()
                                .xsmall()
                                .selected(
                                    site_policy == cnx_runtime::BrowserSiteDownloadPolicy::Allow,
                                )
                                .child(self.tr(dl_zh, dl_en))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cycle_browser_site_download_policy_action(cx);
                                }))
                        })
                        .child(
                            Button::new("ds-browser-expand-btn")
                                .ghost()
                                .xsmall()
                                .selected(self.dev_preview.preview_canvas_expanded)
                                .child(if self.dev_preview.preview_canvas_expanded {
                                    self.tr("收起画布 (240px)", "Compact (240px)")
                                } else {
                                    self.tr("展开画布 (520px)", "Expand (520px)")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dev_preview.preview_canvas_expanded =
                                        !this.dev_preview.preview_canvas_expanded;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(self.dev_preview.preview_tools_open, |col| {
                col.child(self.render_browser_dom_audit_strip(colors, cx))
            })
            .when(
                self.native_ui.browser_canvas.is_open()
                    || self.dev_preview.preview_snapshot_image.is_some()
                    || !self.dev_preview.preview_tabs.is_empty(),
                |col| {
                    let tabs = self.dev_preview.preview_tabs.clone();
                    let tab_count = tabs.len();
                    col.child(
                        div()
                            .id("ds-browser-tabs-strip")
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(rgba(colors.card_user_bg))
                            .child(
                                Button::new("ds-tab-new-btn")
                                    .secondary()
                                    .xsmall()
                                    .child(self.tr("+ 新标签", "+ Tab"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.new_live_cdp_tab_action(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("ds-tab-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .tooltip(format!(
                                        "{} ({})",
                                        self.tr("同步当前浏览器标签页", "Sync browser tabs"),
                                        crate::ui_primitives::shortcut_label(
                                            "⌘⇧B",
                                            "Ctrl+Shift+B"
                                        )
                                    ))
                                    .child("⟳")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_live_cdp_tabs_action(cx);
                                    })),
                            )
                            .children(tabs.into_iter().take(8).enumerate().map(|(t_idx, tab)| {
                                let tid_act = tab.id.clone();
                                let tid_close = tab.id.clone();
                                let raw_lbl = if !tab.title.trim().is_empty()
                                    && tab.title.trim() != "about:blank"
                                {
                                    tab.title.trim()
                                } else if !tab.url.trim().is_empty() {
                                    tab.url
                                        .trim_start_matches("https://")
                                        .trim_start_matches("http://")
                                } else {
                                    "New Tab"
                                };
                                let short_lbl: String = raw_lbl.chars().take(20).collect();
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(1.))
                                    .rounded(px(5.))
                                    .border_1()
                                    .border_color(if tab.active {
                                        rgb(colors.link)
                                    } else {
                                        rgba(colors.card_border)
                                    })
                                    .bg(rgb(colors.card_bg))
                                    .child(
                                        Button::new(("ds-tab-activate", t_idx))
                                            .ghost()
                                            .xsmall()
                                            .selected(tab.active)
                                            .tooltip(format!("{}\n{}", tab.title, tab.url))
                                            .child(short_lbl)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.activate_live_cdp_tab_action(
                                                    tid_act.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .when(tab_count > 1, |pill| {
                                        pill.child(
                                            Button::new(("ds-tab-close", t_idx))
                                                .ghost()
                                                .xsmall()
                                                .child("×")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.close_live_cdp_tab_action(
                                                        tid_close.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                    })
                            })),
                    )
                },
            )
            .when(!self.preferences.browser_url_history.is_empty(), |col| {
                let hist = self.preferences.browser_url_history.clone();
                col.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(self.tr("最近访问:", "Recent:")),
                        )
                        .children(hist.into_iter().take(6).enumerate().map(|(h_idx, h_url)| {
                            let nav_url = h_url.clone();
                            let short_lbl: String = h_url
                                .trim_start_matches("https://")
                                .trim_start_matches("http://")
                                .chars()
                                .take(28)
                                .collect();
                            Button::new(("ds-url-hist", h_idx))
                                .ghost()
                                .xsmall()
                                .tooltip(h_url)
                                .child(short_lbl)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(ref dp) = this.dev_preview.inputs {
                                        let u = nav_url.clone();
                                        dp.preview_url_input
                                            .update(cx, |inp, cx| inp.set_value(u, window, cx));
                                    }
                                    this.capture_cdp_preview_action(cx);
                                }))
                        })),
                )
            })
            .when_some(self.aux_ui.browser_dirty_nav_confirm.clone(), |col, pending_target| {
                let is_closing = pending_target == "__CLOSE__";
                col.child(
                    div()
                        .id("browser-beforeunload-confirm-bar")
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(colors.link))
                        .bg(rgba(colors.card_user_bg))
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(colors.text_primary))
                                .child(if is_closing {
                                    self.tr(
                                        "当前页面包含未保存表单输入，确认放弃修改并关闭画布？",
                                        "Unsaved form changes detected on this page. Close anyway?",
                                    )
                                } else {
                                    self.tr(
                                        "当前页面包含未保存表单输入，确认离开并跳转新地址？",
                                        "Unsaved form changes detected. Leave this page anyway?",
                                    )
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    Button::new("browser-beforeunload-stay")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("留在当前页", "Stay"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.aux_ui.browser_dirty_nav_confirm = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("browser-beforeunload-leave")
                                        .primary()
                                        .xsmall()
                                        .child(self.tr("放弃修改并继续", "Leave Page"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.confirm_browser_dirty_navigation_action(window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .items_center()
                    .child(
                        Button::new("ds-nav-back-btn")
                            .ghost()
                            .xsmall()
                            .disabled(self.dev_preview.preview_cdp_busy)
                            .child("←")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_cdp_interact_action(
                                    cnx_runtime::CdpInteractionKind::Back,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("ds-nav-fwd-btn")
                            .ghost()
                            .xsmall()
                            .disabled(self.dev_preview.preview_cdp_busy)
                            .child("→")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_cdp_interact_action(
                                    cnx_runtime::CdpInteractionKind::Forward,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("ds-nav-reload-btn")
                            .ghost()
                            .xsmall()
                            .disabled(self.dev_preview.preview_cdp_busy)
                            .child("↻")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_cdp_interact_action(
                                    cnx_runtime::CdpInteractionKind::Reload,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("ds-scroll-up-btn")
                            .ghost()
                            .xsmall()
                            .disabled(self.dev_preview.preview_cdp_busy)
                            .child("↑")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_cdp_interact_action(
                                    cnx_runtime::CdpInteractionKind::Scroll {
                                        x_norm: 0.5,
                                        y_norm: 0.5,
                                        delta_y: -360.0,
                                    },
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("ds-scroll-down-btn")
                            .ghost()
                            .xsmall()
                            .disabled(self.dev_preview.preview_cdp_busy)
                            .child("↓")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preview_cdp_interact_action(
                                    cnx_runtime::CdpInteractionKind::Scroll {
                                        x_norm: 0.5,
                                        y_norm: 0.5,
                                        delta_y: 360.0,
                                    },
                                    cx,
                                );
                            })),
                    )
                    .when(self.overlay_ui.preview_mode == PreviewInteractionMode::Interact, |row| {
                        row.when_some(self.dev_preview.inputs.as_ref(), |row, dp_inputs| {
                            row.child(div().flex_1().min_w(px(120.)).child(Input::new(&dp_inputs.preview_type_input).h(px(24.))))
                        })
                            .child(
                                Button::new("ds-type-send-btn")
                                    .secondary()
                                    .xsmall()
                                    .child(self.tr("输入+回车", "Type & Enter"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.preview_send_typed_text(true, window, cx);
                                    })),
                            )
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .items_center()
                    .when_some(snap.detected_url.clone(), |row, url| {
                        let open_url = url.clone();
                        row.child(
                            Button::new("ds-open-url-btn")
                                .secondary()
                                .xsmall()
                                .child(format!("↗ {url}"))
                                .on_click(move |_, _, _| {
                                    let _ = crate::open_external::open_external_url(&open_url);
                                }),
                        )
                    })
                    .child(
                        Button::new("ds-verify-ai-btn")
                            .primary()
                            .xsmall()
                            .disabled(self.is_executing)
                            .child(self.tr("浏览器截图并反馈 AI", "Inspect Preview with AI"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.capture_preview_and_ask_agent(cx);
                            })),
                    )
                    .child(
                        Button::new("ds-visual-snap-btn")
                            .secondary()
                            .xsmall()
                            .child(self.tr("区域截图打点", "Region & Annotate"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.capture_preview_snapshot_for_pins(cx);
                            })),
                    ),
            )
            .child(self.agent_processes_strip(colors, cx))
            .child(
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
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("本机监听端口探测 (Dev Ports)", "Local Listening Ports"),
                                        self.dev_tools.local_dev_ports.len()
                                    )),
                            )
                            .child(
                                Button::new("ds-ports-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.dev_tools.local_dev_ports_loading)
                                    .child(if self.dev_tools.local_dev_ports_loading {
                                        self.tr("扫描中...", "Scanning...")
                                    } else {
                                        self.tr("扫描端口", "Scan Ports")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_local_dev_ports_action(cx);
                                    })),
                            ),
                    )
                    .when(!self.dev_tools.local_dev_ports_notice.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(self.dev_tools.local_dev_ports_notice.clone()),
                        )
                    })
                    .when(!self.dev_tools.local_dev_ports.is_empty(), |col| {
                        col.child(
                            div()
                                .id("ds-ports-list-scroll")
                                .max_h(px(115.))
                                .overflow_y_scroll()
                                .v_flex()
                                .gap(px(2.))
                                .children(self.dev_tools.local_dev_ports.iter().take(15).map(|lp| {
                                    let port = lp.port;
                                    let pid = lp.pid;
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(4.))
                                        .bg(rgba(colors.card_user_bg))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_size(px(10.5))
                                                .child(format!(
                                                    ":{} · {} (PID {})",
                                                    lp.port, lp.process_name, lp.pid
                                                )),
                                        )
                                        .child(
                                            Button::new(format!("ds-port-open-{port}-{pid}"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("预览", "Open"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_local_port_in_preview_action(port, window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("ds-port-api-{port}-{pid}"))
                                                .ghost()
                                                .xsmall()
                                                .child("API")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.prefill_http_scratchpad_port_action(port, window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("ds-port-copy-{port}-{pid}"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("复制", "Copy"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let url = format!("http://127.0.0.1:{port}");
                                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                        url.clone(),
                                                    ));
                                                    this.dev_tools.local_dev_ports_notice = format!("Copied {url}");
                                                    this.notify_review(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("ds-port-kill-{port}-{pid}"))
                                                .danger()
                                                .xsmall()
                                                .child("Kill")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.kill_local_port_pid_action(pid, cx);
                                                })),
                                        )
                                })),
                        )
                    }),
            )
            .child(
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
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("ds-containers-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.dev_tools.containers_open)
                                    .child(format!(
                                        "{} ({})",
                                        self.tr("本地容器 (Docker / Podman)", "Local Containers"),
                                        self.dev_tools.local_containers.len()
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dev_tools.containers_open = !this.dev_tools.containers_open;
                                        if this.dev_tools.containers_open && this.dev_tools.local_containers.is_empty() {
                                            this.refresh_local_containers_action(cx);
                                        } else {
                                            this.notify_review(cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("ds-containers-refresh-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.dev_tools.containers_loading)
                                    .child(if self.dev_tools.containers_loading {
                                        self.tr("扫描中...", "Scanning...")
                                    } else {
                                        self.tr("刷新容器", "Refresh")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dev_tools.containers_open = true;
                                        this.refresh_local_containers_action(cx);
                                    })),
                            ),
                    )
                    .when(self.dev_tools.containers_open, |col| {
                        col.when(!self.dev_tools.containers_notice.is_empty(), |c| {
                            c.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgba(colors.foreground_subtle))
                                    .child(self.dev_tools.containers_notice.clone()),
                            )
                        })
                        .children(self.dev_tools.local_containers.iter().take(12).map(|ct| {
                            let id_logs = ct.id.clone();
                            let id_start = ct.id.clone();
                            let id_stop = ct.id.clone();
                            let id_restart = ct.id.clone();
                            let running = ct.state.eq_ignore_ascii_case("running");
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .px(px(6.))
                                .py(px(3.))
                                .rounded(px(4.))
                                .bg(rgba(colors.card_user_bg))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .child(format!(
                                            "[{}] {} ({}) · {}",
                                            ct.state, ct.name, ct.image, ct.status
                                        )),
                                )
                                .child(
                                    Button::new(format!("ct-logs-{}", ct.id))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("日志", "Logs"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.inspect_container_logs_action(id_logs.clone(), cx);
                                        })),
                                )
                                .when(!running, |r| {
                                    r.child(
                                        Button::new(format!("ct-start-{}", ct.id))
                                            .secondary()
                                            .xsmall()
                                            .child(self.tr("启动", "Start"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.control_local_container_action(
                                                    id_start.clone(),
                                                    "start",
                                                    cx,
                                                );
                                            })),
                                    )
                                })
                                .when(running, |r| {
                                    r.child(
                                        Button::new(format!("ct-restart-{}", ct.id))
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("重启", "Restart"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.control_local_container_action(
                                                    id_restart.clone(),
                                                    "restart",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("ct-stop-{}", ct.id))
                                            .danger()
                                            .xsmall()
                                            .child(self.tr("停止", "Stop"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.control_local_container_action(
                                                    id_stop.clone(),
                                                    "stop",
                                                    cx,
                                                );
                                            })),
                                    )
                                })
                        }))
                        .when_some(self.dev_tools.container_logs_preview.clone(), |c, (cid, logs)| {
                            c.child(
                                div()
                                    .id("ct-logs-scroll")
                                    .max_h(px(140.))
                                    .overflow_y_scroll()
                                    .p(px(6.))
                                    .rounded(px(4.))
                                    .bg(rgb(colors.root_bg))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(px(10.))
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .justify_between()
                                            .child(div().text_size(px(10.)).child(format!("Logs: {cid}")))
                                            .child(
                                                Button::new("ct-logs-close")
                                                    .ghost()
                                                    .xsmall()
                                                    .child("×")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.dev_tools.container_logs_preview = None;
                                                        this.notify_review(cx);
                                                    })),
                                            ),
                                    )
                                    .child(logs),
                            )
                        })
                    }),
            )
            .child(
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
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("ds-http-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.dev_tools.http_scratchpad_open)
                                    .child(self.tr("本地 HTTP / API 调试台", "Local HTTP / REST Scratchpad"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dev_tools.http_scratchpad_open = !this.dev_tools.http_scratchpad_open;
                                        this.notify_review(cx);
                                    })),
                            ),
                    )
                    .when(self.dev_tools.http_scratchpad_open, |card| {
                        card.child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    Button::new("ds-http-method-btn")
                                        .secondary()
                                        .xsmall()
                                        .child(self.dev_tools.http_scratchpad_method.clone())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cycle_http_scratchpad_method_action(cx);
                                        })),
                                )
                                .child(div().flex_1().child(Input::new(&self.dev_tools.http_scratchpad_url_input).h(px(24.))))
                                .child(
                                    Button::new("ds-http-send-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(self.dev_tools.http_scratchpad_busy)
                                        .child(if self.dev_tools.http_scratchpad_busy {
                                            self.tr("请求中...", "Sending...")
                                        } else {
                                            self.tr("发送", "Send")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_local_http_request_action(cx);
                                        })),
                                ),
                        )
                        .child(Textarea::new(&self.dev_tools.http_scratchpad_headers_input).text_size(px(10.5)))
                        .when(self.dev_tools.http_scratchpad_method != "GET", |c| {
                            c.child(Textarea::new(&self.dev_tools.http_scratchpad_body_input).text_size(px(10.5)))
                        })
                        .when(!self.dev_tools.http_scratchpad_error.is_empty(), |c| {
                            c.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(colors.workflow_error))
                                    .child(self.dev_tools.http_scratchpad_error.clone()),
                            )
                        })
                        .when_some(self.dev_tools.http_scratchpad_response.clone(), |c, resp| {
                            let body_copy = resp.body.clone();
                            c.child(
                                div()
                                    .v_flex()
                                    .gap(px(3.))
                                    .p(px(6.))
                                    .rounded(px(6.))
                                    .bg(rgba(colors.card_user_bg))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .font_semibold()
                                                    .child(format!(
                                                        "HTTP {} {} · {} ms{}",
                                                        resp.status,
                                                        resp.status_text,
                                                        resp.elapsed_ms,
                                                        if resp.truncated { " (truncated)" } else { "" }
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .gap(px(4.))
                                                    .child(
                                                        Button::new("ds-http-copy-btn")
                                                            .ghost()
                                                            .xsmall()
                                                            .child(self.tr("复制", "Copy"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                                    body_copy.clone(),
                                                                ));
                                                                this.status_message = "Copied HTTP response".into();
                                                                cx.notify();
                                                            })),
                                                    )
                                                    .child(
                                                        Button::new("ds-http-ai-btn")
                                                            .secondary()
                                                            .xsmall()
                                                            .disabled(self.is_executing)
                                                            .child(self.tr("AI 排查", "Ask AI"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.ask_ai_about_http_response_action(cx);
                                                            })),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("ds-http-resp-scroll")
                                            .max_h(px(140.))
                                            .overflow_y_scroll()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(10.))
                                            .child(resp.body),
                                    ),
                            )
                        })
                    }),
            )
            .when(
                !self.dev_preview.preview_console_errors.is_empty() || !self.dev_preview.preview_failed_requests.is_empty(),
                |col| {
                    col.child(
                        div()
                            .p(px(6.))
                            .rounded(px(6.))
                            .bg(rgba(colors.destructive_surface))
                            .v_flex()
                            .gap(px(2.))
                            .children(self.dev_preview.preview_console_errors.iter().take(4).map(|err| {
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(colors.workflow_error))
                                    .truncate()
                                    .child(format!("[console] {err}"))
                            }))
                            .children(self.dev_preview.preview_failed_requests.iter().take(4).map(|req| {
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(colors.workflow_error))
                                    .truncate()
                                    .child(format!("[http] {req}"))
                            }))
                            .child(
                                div()
                                    .pt(px(2.))
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(format!(
                                                "{} console / {} network",
                                                self.dev_preview.preview_console_errors.len(),
                                                self.dev_preview.preview_failed_requests.len()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                Button::new("ds-errors-clear-btn")
                                                    .ghost()
                                                    .xsmall()
                                                    .child(self.tr("清空", "Clear"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.clear_preview_runtime_errors(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("ds-errors-send-ai-btn")
                                                    .primary()
                                                    .xsmall()
                                                    .child(self.tr("发送报错给 AI", "Send Errors to AI"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.send_preview_errors_to_ai(window, cx);
                                                    })),
                                            ),
                                    ),
                            ),
                    )
                },
            )
            .when_some(self.dev_preview.preview_snapshot_image.clone(), |col, img_handle| {
                let bounds_write = self.dev_preview.preview_canvas_bounds.clone();
                let bounds_read = self.dev_preview.preview_canvas_bounds.clone();
                let bounds_right = self.dev_preview.preview_canvas_bounds.clone();
                let bounds_move = self.dev_preview.preview_canvas_bounds.clone();
                let bounds_scroll = self.dev_preview.preview_canvas_bounds.clone();
                let canvas_focus = self.dev_preview.preview_canvas_focus.clone();
                let canvas_focus_click = canvas_focus.clone();
                let expanded = self.dev_preview.preview_canvas_expanded;
                col.child(
                    div()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(colors.card_border))
                        .bg(rgb(colors.card_bg))
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .id("ds-preview-click-canvas")
                                .relative()
                                .cursor_crosshair()
                                .when_some(canvas_focus, |el, fh| el.track_focus(&fh))
                                .on_key_down(cx.listener(
                                    |this, ev: &gpui::KeyDownEvent, _window, cx| {
                                        this.handle_browser_canvas_key_down(ev, cx);
                                        cx.stop_propagation();
                                    },
                                ))
                                .on_key_up(cx.listener(
                                    |this, ev: &gpui::KeyUpEvent, _window, cx| {
                                        this.handle_browser_canvas_key_up(ev, cx);
                                        cx.stop_propagation();
                                    },
                                ))
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                                        if let Some(ref fh) = canvas_focus_click {
                                            window.focus(fh, cx);
                                        }
                                        if let Ok(guard) = bounds_read.lock() {
                                            if let Some(b) = *guard {
                                                let w = f32::from(b.size.width).max(1.0);
                                                let h = f32::from(b.size.height).max(1.0);
                                                let x = (f32::from(ev.position.x - b.origin.x) / w)
                                                    .clamp(0.0, 1.0);
                                                let y = (f32::from(ev.position.y - b.origin.y) / h)
                                                    .clamp(0.0, 1.0);
                                                if this.overlay_ui.preview_mode
                                                    == PreviewInteractionMode::Interact
                                                {
                                                    this.preview_cdp_interact_action(
                                                        cnx_runtime::CdpInteractionKind::Click {
                                                            x_norm: x,
                                                            y_norm: y,
                                                        },
                                                        cx,
                                                    );
                                                } else {
                                                    this.handle_preview_canvas_click(
                                                        x, y, window, cx,
                                                    );
                                                }
                                            }
                                        }
                                    }),
                                )
                                .on_mouse_down(
                                    gpui::MouseButton::Right,
                                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _window, cx| {
                                        if this.overlay_ui.preview_mode
                                            != PreviewInteractionMode::Interact
                                        {
                                            return;
                                        }
                                        if let Ok(guard) = bounds_right.lock() {
                                            if let Some(b) = *guard {
                                                let w = f32::from(b.size.width).max(1.0);
                                                let h = f32::from(b.size.height).max(1.0);
                                                let x = (f32::from(ev.position.x - b.origin.x) / w)
                                                    .clamp(0.0, 1.0);
                                                let y = (f32::from(ev.position.y - b.origin.y) / h)
                                                    .clamp(0.0, 1.0);
                                                this.preview_cdp_interact_action(
                                                    cnx_runtime::CdpInteractionKind::RightClick {
                                                        x_norm: x,
                                                        y_norm: y,
                                                    },
                                                    cx,
                                                );
                                            }
                                        }
                                    }),
                                )
                                .on_mouse_move(cx.listener(
                                    move |this, ev: &gpui::MouseMoveEvent, _window, cx| {
                                        if this.overlay_ui.preview_mode
                                            != PreviewInteractionMode::Interact
                                            || !this.native_ui.browser_canvas.is_takeover_active()
                                            || this.dev_preview.preview_cdp_busy
                                        {
                                            return;
                                        }
                                        let now = std::time::Instant::now();
                                        if this
                                            .dev_preview
                                            .preview_last_hover_at
                                            .is_some_and(|t| {
                                                now.duration_since(t)
                                                    < std::time::Duration::from_millis(220)
                                            })
                                        {
                                            return;
                                        }
                                        if let Ok(guard) = bounds_move.lock() {
                                            if let Some(b) = *guard {
                                                let w = f32::from(b.size.width).max(1.0);
                                                let h = f32::from(b.size.height).max(1.0);
                                                let x = (f32::from(ev.position.x - b.origin.x) / w)
                                                    .clamp(0.0, 1.0);
                                                let y = (f32::from(ev.position.y - b.origin.y) / h)
                                                    .clamp(0.0, 1.0);
                                                this.dev_preview.preview_last_hover_at = Some(now);
                                                this.preview_cdp_interact_action(
                                                    cnx_runtime::CdpInteractionKind::MouseMove {
                                                        x_norm: x,
                                                        y_norm: y,
                                                    },
                                                    cx,
                                                );
                                            }
                                        }
                                    },
                                ))
                                .on_scroll(cx.listener(
                                    move |this, ev: &gpui::ScrollEvent, window, cx| {
                                        if this.overlay_ui.preview_mode
                                            != PreviewInteractionMode::Interact
                                            || this.dev_preview.preview_cdp_busy
                                        {
                                            return;
                                        }
                                        let dy = -f32::from(
                                            ev.delta
                                                .pixel_delta_for_viewport(px(40.0), window.viewport_size())
                                                .y,
                                        );
                                        if dy.abs() < 4.0 {
                                            return;
                                        }
                                        if let Ok(guard) = bounds_scroll.lock() {
                                            if let Some(b) = *guard {
                                                let w = f32::from(b.size.width).max(1.0);
                                                let h = f32::from(b.size.height).max(1.0);
                                                let x = (f32::from(ev.position.x - b.origin.x) / w)
                                                    .clamp(0.0, 1.0);
                                                let y = (f32::from(ev.position.y - b.origin.y) / h)
                                                    .clamp(0.0, 1.0);
                                                cx.stop_propagation();
                                                this.preview_cdp_interact_action(
                                                    cnx_runtime::CdpInteractionKind::Scroll {
                                                        x_norm: x,
                                                        y_norm: y,
                                                        delta_y: dy.clamp(-720.0, 720.0),
                                                    },
                                                    cx,
                                                );
                                            }
                                        }
                                    },
                                ))
                                .child(
                                    gpui_kit::img(img_handle)
                                        .max_h(if expanded { px(520.) } else { px(240.) })
                                        .w_full()
                                        .object_fit(gpui_kit::ObjectFit::Contain)
                                        .rounded(px(6.)),
                                )
                                .child(
                                    div().absolute().inset_0().child(
                                        gpui::canvas(
                                            move |bounds, _, _| bounds,
                                            move |_bounds, bounds, _, _| {
                                                if let Ok(mut slot) = bounds_write.lock() {
                                                    *slot = Some(bounds);
                                                }
                                            },
                                        )
                                        .size_full(),
                                    ),
                                )
                                .children(
                                    self.dev_preview
                                        .preview_pins
                                        .iter()
                                        .enumerate()
                                        .map(|(pin_idx, pin)| {
                                            div()
                                                .id(format!("ds-canvas-pin-{pin_idx}"))
                                                .absolute()
                                                .left(relative(pin.x_norm.clamp(0.02, 0.98)))
                                                .top(relative(pin.y_norm.clamp(0.04, 0.96)))
                                                .ml(px(-11.))
                                                .mt(px(-11.))
                                                .w(px(22.))
                                                .h(px(22.))
                                                .rounded_full()
                                                .bg(rgb(colors.link))
                                                .border_2()
                                                .border_color(rgb(0xffffff))
                                                .shadow_md()
                                                .h_flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(10.5))
                                                .font_semibold()
                                                .text_color(rgb(0xffffff))
                                                .child(format!("{}", pin_idx + 1))
                                        }),
                                )
                                .when_some(
                                    self.dev_preview.preview_pending_pin,
                                    |canvas_div, (px_norm, py_norm)| {
                                        let next_num = self.dev_preview.preview_pins.len() + 1;
                                        canvas_div.child(
                                            div()
                                                .id("ds-canvas-pending-pin")
                                                .absolute()
                                                .left(relative(px_norm.clamp(0.02, 0.98)))
                                                .top(relative(py_norm.clamp(0.04, 0.96)))
                                                .ml(px(-12.))
                                                .mt(px(-12.))
                                                .w(px(24.))
                                                .h(px(24.))
                                                .rounded_full()
                                                .bg(rgb(colors.workflow_active))
                                                .border_2()
                                                .border_color(rgb(0xffffff))
                                                .shadow_md()
                                                .h_flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(10.5))
                                                .font_semibold()
                                                .text_color(rgb(0xffffff))
                                                .child(format!("{next_num}")),
                                        )
                                    },
                                ),
                        )
                        .when_some(self.dev_preview.preview_last_dom_hit.as_ref().filter(|h| !h.selector.is_empty()), |box_div, hit| {
                            let rect_tag = match (hit.rect_x, hit.rect_y, hit.rect_w, hit.rect_h) {
                                (Some(rx), Some(ry), Some(rw), Some(rh)) => format!(
                                    " @({:.0}%,{:.0}% {:.0}x{:.0}%)",
                                    rx * 100.0,
                                    ry * 100.0,
                                    rw * 100.0,
                                    rh * 100.0
                                ),
                                _ => String::new(),
                            };
                            box_div
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(colors.link))
                                        .truncate()
                                        .child(format!("Picked DOM: `{}`{} ({})", hit.selector, rect_tag, hit.styles)),
                                )
                                .when_some(self.dev_preview.inputs.as_ref(), |col, dp_inputs| {
                                    col.child(
                                        div()
                                            .id("ds-style-adjust-bar")
                                            .p(px(6.))
                                            .rounded(px(6.))
                                            .bg(rgba(colors.card_user_bg))
                                            .v_flex()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .font_semibold()
                                                            .child(self.tr(
                                                                "样式实时微调 (Style Adjust · 预览后随批注发给 AI)",
                                                                "Style Adjust (Live DOM Preview -> Send to AI)",
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("ds-style-live-apply-btn")
                                                            .primary()
                                                            .xsmall()
                                                            .disabled(self.dev_preview.preview_cdp_busy)
                                                            .child(self.tr("实时预览", "Live Apply"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.apply_live_cdp_style_adjust_action(cx);
                                                            })),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w(px(110.))
                                                            .child(Input::new(&dp_inputs.style_text_input).h(px(24.))),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(64.))
                                                            .child(Input::new(&dp_inputs.style_font_input).h(px(24.))),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(88.))
                                                            .child(Input::new(&dp_inputs.style_color_input).h(px(24.))),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(88.))
                                                            .child(Input::new(&dp_inputs.style_bg_input).h(px(24.))),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(84.))
                                                            .child(Input::new(&dp_inputs.style_padding_input).h(px(24.))),
                                                    ),
                                            ),
                                    )
                                })
                        })
                        .when_some(self.dev_preview.inputs.as_ref(), |box_div, dp_inputs| {
                            let next_num = self.dev_preview.preview_pins.len() + 1;
                            let coord_badge = if let Some((px_norm, py_norm)) =
                                self.dev_preview.preview_pending_pin
                            {
                                format!("#{next_num} @({:.0}%, {:.0}%)", px_norm * 100.0, py_norm * 100.0)
                            } else {
                                self.tr("点击上方画面打点", "Click canvas to pin").to_string()
                            };
                            box_div.child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(7.))
                                            .py(px(3.))
                                            .rounded(px(6.))
                                            .bg(rgba(colors.card_user_bg))
                                            .text_size(px(10.5))
                                            .font_medium()
                                            .text_color(if self.dev_preview.preview_pending_pin.is_some() {
                                                rgb(colors.workflow_active)
                                            } else {
                                                rgba(colors.foreground_subtle)
                                            })
                                            .child(coord_badge),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(Input::new(&dp_inputs.preview_pin_note_input).h(px(26.))),
                                    )
                                    .child(
                                        Button::new("ds-add-pin-btn")
                                            .secondary()
                                            .xsmall()
                                            .child(self.tr("+ 添加批注", "+ Add Pin"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_preview_visual_pin(window, cx);
                                            })),
                                    ),
                            )
                        })
                        .when(!self.dev_preview.preview_pins.is_empty(), |box_div| {
                            box_div.child(
                                div()
                                    .v_flex()
                                    .gap(px(3.))
                                    .children(self.dev_preview.preview_pins.iter().enumerate().map(|(i, p)| {
                                        let sel = p
                                            .selector
                                            .as_deref()
                                            .filter(|s| !s.is_empty())
                                            .map(|s| format!(" [`{s}`]"))
                                            .unwrap_or_default();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(rgba(colors.card_user_bg))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .text_color(rgba(colors.foreground_subtle))
                                                    .child(format!(
                                                        "#{} ({:.0}%, {:.0}%){} {}",
                                                        i + 1,
                                                        p.x_norm * 100.0,
                                                        p.y_norm * 100.0,
                                                        sel,
                                                        p.note
                                                    )),
                                            )
                                            .child(
                                                Button::new(format!("ds-del-pin-{i}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(Glyph::X)
                                                    .tooltip(self.tr("移除该批注", "Remove pin"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_preview_visual_pin(i, cx);
                                                    })),
                                            )
                                    })),
                            )
                        })
                        .child(
                            div()
                                .h_flex()
                                .justify_between()
                                .gap_2()
                                .child(
                                    Button::new("ds-clear-pins-btn")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("清空标记", "Clear Pins"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_preview_visual_pins(cx);
                                        })),
                                )
                                .child(
                                    Button::new("ds-send-pins-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(self.is_executing)
                                        .child(self.tr("发送批注给 AI 修复", "Send Annotated UI to AI"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_preview_visual_comments_to_composer(cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(!self.dev_preview.dev_server_notice.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgba(colors.foreground_subtle))
                        .child(self.dev_preview.dev_server_notice.clone()),
                )
            })
            .child(
                div()
                    .id("ds-logs-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgba(colors.card_border))
                    .bg(rgb(colors.card_bg))
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(11.))
                    .v_flex()
                    .gap(px(2.))
                    .children(snap.logs.into_iter().rev().take(80).rev().map(|line| {
                        div().text_color(rgba(colors.foreground_subtle)).child(line)
                    })),
            )
            .into_any_element()
    }
}
