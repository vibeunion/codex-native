use super::*;

impl PiDesktopApp {
    pub(super) fn files_browser_preview_col(
        &self,
        is_remote: bool,
        dark: bool,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(rel_file) = self.ws_ops.selected_preview_file.clone() {
            let cached_lines: std::sync::Arc<Vec<CachedStyledLine>> = {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                self.ws_ops.preview_file_content.hash(&mut hasher);
                let content_len = self.ws_ops.preview_file_content.len();
                let content_hash = hasher.finish();
                let mut cache = self.caches.file_preview_cache.borrow_mut();
                if let Some(cached) = cache.as_ref().filter(|c| {
                    c.path == rel_file
                        && c.content_len == content_len
                        && c.content_hash == content_hash
                        && c.dark == dark
                }) {
                    cached.lines.clone()
                } else {
                    let built: std::sync::Arc<Vec<CachedStyledLine>> = std::sync::Arc::new(
                        self.ws_ops
                            .preview_file_content
                            .lines()
                            .take(4000)
                            .map(|line| syntax_line_to_styled(&rel_file, line.to_owned(), dark))
                            .collect(),
                    );
                    *cache = Some(CachedFilePreview {
                        path: rel_file.clone(),
                        content_len,
                        content_hash,
                        dark,
                        lines: built.clone(),
                    });
                    built
                }
            };
            let lo = self.ws_ops.preview_line_start;
            let hi = self.ws_ops.preview_line_end.or(lo);
            let range_badge = match (lo, hi) {
                (Some(a), Some(b)) => format!("L{}-L{}", a.min(b), a.max(b)),
                _ => self.tr("点击行号选择范围", "Click lines to select").into(),
            };
            div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .px_2()
                        .py(px(6.))
                        .border_b_1()
                        .border_color(rgba(colors.card_border))
                        .child(
                            div()
                                .text_size(px(11.))
                                .truncate()
                                .font_medium()
                                .child({
                                    let dirty = self.ws_ops.preview_edit_mode
                                        && self.ws_ops.preview_edit_input.read(cx).value().as_ref()
                                            != self.ws_ops.preview_file_content.as_str();
                                    format!(
                                        "{rel_file}{} · {range_badge}",
                                        if dirty { " •" } else { "" }
                                    )
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap(px(4.))
                                .child({
                                    let is_pinned = self
                                        .project_overrides
                                        .pinned_files
                                        .contains(&rel_file);
                                    let pin_target = rel_file.clone();
                                    Button::new("pin-preview-file")
                                        .ghost()
                                        .xsmall()
                                        .selected(is_pinned)
                                        .child(if is_pinned {
                                            self.tr("取消固定", "Unpin")
                                        } else {
                                            self.tr("固定上下文", "Pin")
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_pin_workspace_file(
                                                pin_target.clone(),
                                                cx,
                                            );
                                        }))
                                })
                                .when(!is_remote, |r| {
                                    let edit_active = self.ws_ops.preview_edit_mode;
                                    r.child(
                                        Button::new("open-file-ide-btn")
                                            .ghost()
                                            .xsmall()
                                            .child("IDE")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_preview_file_in_ide(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("outline-preview-file-btn")
                                            .ghost()
                                            .xsmall()
                                            .selected(self.dev_tools.file_outline_open)
                                            .child(self.tr("大纲", "Outline"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dev_tools.file_outline_open = !this.dev_tools.file_outline_open;
                                                this.notify_review(cx);
                                            })),
                                    )
                                    .when(
                                        self.ws_ops.file_preview_pdf.is_none()
                                            && self.dev_tools.file_preview_sqlite.is_none()
                                            && !self.ws_ops.preview_file_content.is_empty(),
                                        |r| {
                                            let t_cnt = self.cached_file_tests(&rel_file).len();
                                            r.when(t_cnt > 0, |r2| {
                                                r2.child(
                                                    Button::new("file-tests-toggle-btn")
                                                        .ghost()
                                                        .xsmall()
                                                        .selected(self.dev_tools.file_tests_open)
                                                        .child(format!("Tests ({t_cnt})"))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.dev_tools.file_tests_open = !this.dev_tools.file_tests_open;
                                                            this.notify_review(cx);
                                                        })),
                                                )
                                            })
                                        },
                                    )
                                    .when(
                                        self.dev_tools.file_preview_tabular.is_some() && self.dev_tools.file_tabular_raw_mode,
                                        |r| {
                                            r.child(
                                                Button::new("tabular-back-to-table-btn")
                                                    .secondary()
                                                    .xsmall()
                                                    .child(self.tr("表格视图", "Table"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.dev_tools.file_tabular_raw_mode = false;
                                                        this.notify_review(cx);
                                                    })),
                                            )
                                        },
                                    )
                                    .when(self.dev_tools.file_preview_markdown.is_some(), |r| {
                                        r.child(
                                            Button::new("md-mode-toggle-btn")
                                                .ghost()
                                                .xsmall()
                                                .selected(!self.dev_tools.file_markdown_raw_mode)
                                                .child(if self.dev_tools.file_markdown_raw_mode {
                                                    self.tr("渲染视图", "Rendered")
                                                } else {
                                                    self.tr("原文", "Raw")
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.dev_tools.file_markdown_raw_mode =
                                                        !this.dev_tools.file_markdown_raw_mode;
                                                    this.notify_review(cx);
                                                })),
                                        )
                                    })
                                    .when(file_browser::is_html_or_svg_path(&rel_file), |r| {
                                        r.child(
                                            Button::new("html-svg-mode-toggle-btn")
                                                .ghost()
                                                .xsmall()
                                                .selected(!self.dev_tools.html_svg_raw_mode)
                                                .child(if self.dev_tools.html_svg_raw_mode {
                                                    self.tr("原生预览", "Preview")
                                                } else {
                                                    self.tr("源码", "Source")
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.dev_tools.html_svg_raw_mode =
                                                        !this.dev_tools.html_svg_raw_mode;
                                                    this.notify_review(cx);
                                                })),
                                        )
                                    })
                                    .when_some(self.dev_tools.file_preview_json.as_ref(), |r, jinfo| {
                                        r.child(
                                            div()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(rgba(if jinfo.valid {
                                                    (colors.accent_green << 8) | 0x22
                                                } else {
                                                    colors.destructive_surface
                                                }))
                                                .text_size(px(10.))
                                                .text_color(rgb(if jinfo.valid {
                                                    colors.accent_green
                                                } else {
                                                    colors.workflow_error
                                                }))
                                                .child(if jinfo.valid { "JSON OK" } else { "JSON Err" }),
                                        )
                                        .when(jinfo.valid, |r2| {
                                            r2.child(
                                                Button::new("json-prettify-btn")
                                                    .ghost()
                                                    .xsmall()
                                                    .child("Prettify")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.format_preview_json_action(true, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("json-minify-btn")
                                                    .ghost()
                                                    .xsmall()
                                                    .child("Minify")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.format_preview_json_action(false, cx);
                                                    })),
                                            )
                                        })
                                    })
                                    .child(
                                        Button::new("edit-preview-file-btn")
                                            .ghost()
                                            .xsmall()
                                            .selected(edit_active)
                                            .child(if edit_active {
                                                self.tr("预览模式", "Preview")
                                            } else {
                                                self.tr("编辑", "Edit")
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_preview_edit_mode(window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("send-file-snippet")
                                        .primary()
                                        .xsmall()
                                        .child(self.tr("引用片段到对话", "Add Snippet"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.send_preview_snippet_to_chat(window, cx);
                                        })),
                                )
                                .when(!is_remote, |r| {
                                    r.child(
                                        Button::new("file-more-tools-toggle-btn")
                                            .ghost()
                                            .xsmall()
                                            .selected(self.dev_tools.file_more_tools_open)
                                            .child(self.tr("⋯ 更多", "⋯ More"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dev_tools.file_more_tools_open =
                                                    !this.dev_tools.file_more_tools_open;
                                                this.notify_review(cx);
                                            })),
                                    )
                                }),
                        ),
                )
                .when(!is_remote && self.dev_tools.file_more_tools_open, |col| {
                    let copy_rel = rel_file.clone();
                    col.child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .px_2()
                            .py(px(4.))
                            .border_b_1()
                            .border_color(rgba(colors.card_border))
                            .child(
                                Button::new("copy-file-relpath-btn")
                                    .ghost()
                                    .xsmall()
                                    .tooltip(self.tr("复制相对路径", "Copy Relative Path"))
                                    .child(self.tr("路径", "Path"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            copy_rel.clone(),
                                        ));
                                        this.ws_ops.file_tree_notice = format!("Copied {copy_rel}");
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("reveal-file-os-btn")
                                    .ghost()
                                    .xsmall()
                                    .tooltip(self.tr(
                                        "在系统文件管理器中显示",
                                        "Reveal in OS File Manager",
                                    ))
                                    .child(self.tr("访达", "Reveal"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reveal_preview_file_in_os_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("file-set-diff-base-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("设为基准", "Diff Base"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_file_diff_base_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("file-diff-vs-base-btn")
                                    .ghost()
                                    .xsmall()
                                    .disabled(self.dev_tools.file_diff_base.is_none())
                                    .child(self.tr("对比基准", "vs Base"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.diff_file_vs_base_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("file-diff-vs-clip-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("对比剪贴板", "vs Clipboard"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.diff_file_vs_clipboard_action(cx);
                                    })),
                            )
                            .child(
                                Button::new("file-hex-toggle-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(self.dev_tools.file_hex_mode)
                                    .child("Hex / SHA-256")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_file_hex_mode_action(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .px_2()
                            .py(px(4.))
                            .border_b_1()
                            .border_color(rgba(colors.card_border))
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.ws_ops.file_tree_rename_input).h(px(24.))),
                            )
                            .child(
                                Button::new("rename-preview-file-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("重命名", "Rename"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.rename_preview_file_action(window, cx);
                                    })),
                            )
                            .child({
                                let ignore_pat = rel_file.clone();
                                Button::new("ignore-preview-file-btn")
                                    .ghost()
                                    .xsmall()
                                    .child("+ .gitignore")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.append_gitignore_action(ignore_pat.clone(), cx);
                                    }))
                            })
                            .child({
                                let chk_rel = rel_file.clone();
                                Button::new("why-ignored-file-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("忽略规则?", "Why Ignored?"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.explain_preview_file_gitignore_action(
                                            chk_rel.clone(),
                                            cx,
                                        );
                                    }))
                            })
                            .child(
                                Button::new("delete-preview-file-btn")
                                    .ghost()
                                    .xsmall()
                                    .child(self.tr("删除", "Delete"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.delete_preview_file_action(cx);
                                    })),
                            ),
                    )
                })
                .when(
                    self.dev_tools.file_outline_open
                        && self.ws_ops.file_preview_pdf.is_none()
                        && self.dev_tools.file_preview_sqlite.is_none()
                        && !self.ws_ops.preview_file_content.is_empty(),
                    |col| {
                        let syms = {
                            use std::hash::{Hash, Hasher};
                            let mut h = std::collections::hash_map::DefaultHasher::new();
                            self.ws_ops.preview_file_content.hash(&mut h);
                            let content_hash = h.finish();
                            let content_len = self.ws_ops.preview_file_content.len();
                            let mut cache = self.caches.file_outline_cache.borrow_mut();
                            if let Some((c_rel, c_len, c_hash, c_syms)) = cache.as_ref() {
                                if c_rel == &rel_file && *c_len == content_len && *c_hash == content_hash {
                                    c_syms.clone()
                                } else {
                                    let built = std::sync::Arc::new(
                                        file_browser::extract_file_symbol_outline(
                                            &self.ws_ops.preview_file_content,
                                            &rel_file,
                                        ),
                                    );
                                    *cache = Some((rel_file.clone(), content_len, content_hash, built.clone()));
                                    built
                                }
                            } else {
                                let built = std::sync::Arc::new(
                                    file_browser::extract_file_symbol_outline(
                                        &self.ws_ops.preview_file_content,
                                        &rel_file,
                                    ),
                                );
                                *cache = Some((rel_file.clone(), content_len, content_hash, built.clone()));
                                built
                            }
                        };
                        col.child(
                            div()
                                .id("file-outline-scroll")
                                .max_h(px(76.))
                                .overflow_y_scroll()
                                .px_2()
                                .py(px(4.))
                                .border_b_1()
                                .border_color(rgba(colors.card_border))
                                .h_flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .when(syms.is_empty(), |r| {
                                    r.child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(self.tr("未识别到顶层符号声明", "No top-level symbols detected")),
                                    )
                                })
                                .children(syms.iter().take(40).enumerate().map(|(oidx, sym)| {
                                    let rel_jump = rel_file.clone();
                                    let ln = sym.line;
                                    Button::new(format!("fp-sym-{oidx}"))
                                        .ghost()
                                        .xsmall()
                                        .child(format!("{} {} :{}", sym.kind, sym.name, sym.line))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_file_preview_at_line(rel_jump.clone(), ln, cx);
                                        }))
                                })),
                        )
                    },
                )
                .when(
                    self.dev_tools.file_tests_open
                        && self.ws_ops.file_preview_pdf.is_none()
                        && self.dev_tools.file_preview_sqlite.is_none()
                        && !self.ws_ops.preview_file_content.is_empty(),
                    |col| {
                        let detected = self.cached_file_tests(&rel_file);
                        col.child(
                            div()
                                .id("file-tests-scroll")
                                .max_h(px(140.))
                                .overflow_y_scroll()
                                .px_2()
                                .py(px(4.))
                                .border_b_1()
                                .border_color(rgba(colors.card_border))
                                .v_flex()
                                .gap(px(4.))
                                .children(detected.iter().enumerate().map(|(tidx, dt)| {
                                    let rel_j = rel_file.clone();
                                    let dt_line = dt.line;
                                    let cmd_run = dt.command.clone();
                                    let cmd_flaky = dt.command.clone();
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.))
                                        .child(
                                            Button::new(format!("fp-test-jump-{tidx}"))
                                                .ghost()
                                                .xsmall()
                                                .child(format!(
                                                    "[{}] {} :{}",
                                                    dt.runner, dt.name, dt_line
                                                ))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_file_preview_at_line(
                                                        rel_j.clone(),
                                                        dt_line,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap(px(4.))
                                                .child(
                                                    Button::new(format!("fp-test-run-{tidx}"))
                                                        .secondary()
                                                        .xsmall()
                                                        .disabled(self.dev_tools.file_test_busy)
                                                        .child("▶")
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.run_single_file_test_action(
                                                                cmd_run.clone(),
                                                                cx,
                                                            );
                                                        })),
                                                )
                                                .child(
                                                    Button::new(format!("fp-test-flaky-{tidx}"))
                                                        .ghost()
                                                        .xsmall()
                                                        .child("5x")
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.prefill_flaky_runner_and_open(
                                                                    cmd_flaky.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        )
                                }))
                                .when_some(self.dev_tools.file_test_last_result.clone(), |box_el, (cmd, code, out)| {
                                    box_el.child(
                                        div()
                                            .p(px(6.))
                                            .rounded(px(6.))
                                            .bg(rgb(colors.card_bg))
                                            .v_flex()
                                            .gap(px(3.))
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
                                                            .text_size(px(10.))
                                                            .text_color(if code == 0 {
                                                                rgb(colors.accent_green)
                                                            } else {
                                                                rgb(colors.workflow_error)
                                                            })
                                                            .child(format!("exit {code} · {cmd}")),
                                                    )
                                                    .when(code != 0, |r| {
                                                        r.child(
                                                            Button::new("fp-test-ai-fix")
                                                                .secondary()
                                                                .xsmall()
                                                                .disabled(self.is_executing)
                                                                .child(self.tr("AI 修复", "Fix with AI"))
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.ask_ai_fix_single_file_test_action(cx);
                                                                })),
                                                        )
                                                    }),
                                            )
                                            .when(!out.is_empty(), |b| {
                                                b.child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .font_family(cx.theme().mono_font_family.clone())
                                                        .text_color(rgba(colors.foreground_subtle))
                                                        .child(out),
                                                )
                                            }),
                                    )
                                }),
                        )
                    },
                )
                .when_some(self.git_tools.git_ignore_explanation.clone(), |col, msg| {
                    let jump_opt = self.git_tools.git_ignore_source_jump.clone();
                    col.child(
                        div()
                            .px_2()
                            .py(px(3.))
                            .border_b_1()
                            .border_color(rgba(colors.card_border))
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(rgb(colors.link))
                                    .child(msg),
                            )
                            .when_some(jump_opt, |r, (src_file, line_no)| {
                                r.child(
                                    Button::new("jump-gitignore-rule-btn")
                                        .ghost()
                                        .xsmall()
                                        .child(format!("{src_file}:{line_no}"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_file_preview_at_line(
                                                src_file.clone(),
                                                line_no,
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    )
                })
                .when(!self.ws_ops.preview_save_notice.is_empty(), |col| {
                    col.child(
                        div()
                            .px_2()
                            .py(px(3.))
                            .text_size(px(11.))
                            .text_color(rgb(colors.accent_green))
                            .child(self.ws_ops.preview_save_notice.clone()),
                    )
                })
                .when_some(
                    self.dev_tools.file_config_inspect
                        .as_ref()
                        .filter(|_| !self.dev_tools.file_hex_mode),
                    |col, cfg| {
                        let ok = cfg.findings.is_empty();
                        col.child(
                            div()
                                .px_2()
                                .py(px(4.))
                                .border_b_1()
                                .border_color(rgba(colors.card_border))
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(rgba(if ok {
                                                    (colors.accent_green << 8) | 0x22
                                                } else {
                                                    colors.destructive_surface
                                                }))
                                                .text_size(px(10.))
                                                .text_color(rgb(if ok {
                                                    colors.accent_green
                                                } else {
                                                    colors.workflow_error
                                                }))
                                                .child(if ok {
                                                    format!("{} OK", cfg.format)
                                                } else {
                                                    format!("{} {} issues", cfg.format, cfg.findings.len())
                                                }),
                                        )
                                        .children(cfg.sections.iter().take(18).enumerate().map(
                                            |(sidx, sec)| {
                                                let jump_rel = rel_file.clone();
                                                let sl = sec.line;
                                                Button::new(format!("cfg-sec-{sidx}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(format!("{} :{}", sec.path, sec.line))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.open_file_preview_with_line(
                                                            jump_rel.clone(),
                                                            Some(sl),
                                                            cx,
                                                        );
                                                    }))
                                            },
                                        )),
                                )
                                .when(!cfg.findings.is_empty(), |box_col| {
                                    box_col.children(cfg.findings.iter().take(6).map(|f| {
                                        div()
                                            .text_size(px(10.))
                                            .text_color(rgb(colors.workflow_error))
                                            .child(format!("L{}: {}", f.line, f.message))
                                    }))
                                }),
                        )
                    },
                )
                .when_some(self.dev_tools.file_local_diff.as_ref(), |col, diff| {
                    col.child(
                        div()
                            .p_2()
                            .border_b_1()
                            .border_color(rgba(colors.card_border))
                            .bg(rgb(colors.card_bg))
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
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(10.5))
                                            .font_semibold()
                                            .child(format!(
                                                "{} vs {} (+{} -{})",
                                                diff.left_label,
                                                diff.right_label,
                                                diff.added,
                                                diff.removed
                                            )),
                                    )
                                    .child(
                                        Button::new("local-diff-ai-btn")
                                            .secondary()
                                            .xsmall()
                                            .disabled(self.is_executing)
                                            .child(self.tr("AI 解读差异", "AI Explain"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.explain_local_diff_with_ai(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("local-diff-close-btn")
                                            .ghost()
                                            .xsmall()
                                            .child("×")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dev_tools.file_local_diff = None;
                                                this.notify_review(cx);
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .id("file-local-diff-scroll")
                                    .max_h(px(220.))
                                    .overflow_y_scroll()
                                    .v_flex()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(px(10.))
                                    .children(diff.lines.iter().take(250).map(|dl| {
                                        let (prefix, clr) = match dl.kind {
                                            file_browser::LocalDiffKind::Added => {
                                                ("+", colors.accent_green)
                                            }
                                            file_browser::LocalDiffKind::Removed => {
                                                ("-", colors.workflow_error)
                                            }
                                            file_browser::LocalDiffKind::Context => {
                                                (" ", colors.text_primary)
                                            }
                                        };
                                        div()
                                            .text_color(rgb(clr))
                                            .child(format!("{prefix} {}", dl.text))
                                    })),
                            ),
                    )
                })
                .child(if self.dev_tools.file_hex_mode {
                    if let Some(info) = self.dev_tools.file_binary_inspect.as_ref() {
                        div()
                            .id("file-hex-dump-scroll")
                            .v_flex()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_3()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .p_2()
                                    .rounded(px(6.))
                                    .bg(rgba(colors.card_user_bg))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .child(format!(
                                                "{} · {} bytes · SHA-256{}: {}",
                                                info.magic,
                                                info.file_size,
                                                if info.sha256_truncated { " (4MB head)" } else { "" },
                                                info.sha256_hex
                                            )),
                                    )
                                    .child(
                                        Button::new("copy-file-sha256-btn")
                                            .secondary()
                                            .xsmall()
                                            .child("Copy SHA-256")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.copy_file_sha256_action(cx);
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(1.))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(px(10.5))
                                    .text_color(rgb(colors.text_primary))
                                    .children(info.hex_lines.iter().map(|line| div().child(line.clone()))),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .p_3()
                            .text_size(px(11.5))
                            .text_color(rgba(colors.foreground_subtle))
                            .child(self.tr("正在计算 Hex 与 SHA-256…", "Computing Hex & SHA-256…"))
                            .into_any_element()
                    }
                } else if let Some(rich_el) = (!self.ws_ops.preview_edit_mode)
                    .then(|| self.render_rich_file_viewer_if_applicable(&rel_file, cx))
                    .flatten()
                {
                    rich_el
                } else if let Some(pdf) = &self.ws_ops.file_preview_pdf {
                    let page_text = pdf
                        .page_count
                        .map(|p| format!("{p} pages"))
                        .unwrap_or_else(|| "PDF".into());
                    let ext_path = self.active_workspace_dir().join(&rel_file);
                    div()
                        .id("pdf-preview-body")
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgba(colors.card_user_bg))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(format!(
                                            "{page_text} · {} KB · {}{}",
                                            pdf.file_size_bytes / 1024,
                                            pdf.method,
                                            if pdf.truncated { " · truncated" } else { "" }
                                        )),
                                )
                                .child(
                                    Button::new("open-pdf-external-btn")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("系统打开", "Open External"))
                                        .on_click(move |_, _, _| {
                                            let _ = crate::open_external::open_external_url(
                                                &ext_path.display().to_string(),
                                            );
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(rgb(colors.text_primary))
                                .child(gpui_kit::base::SelectableText::new(
                                    "pdf-extracted-text",
                                    if pdf.text.is_empty() {
                                        self.tr("（未提取到可选中文本，可能是扫描版 PDF）", "(No selectable text extracted — scanned PDF?)").into()
                                    } else {
                                        pdf.text.clone()
                                    },
                                )),
                        )
                        .into_any_element()
                } else if let Some(sql_prev) = &self.dev_tools.file_preview_sqlite {
                    div()
                        .id("sqlite-preview-body")
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_semibold()
                                        .child(format!(
                                            "SQLite (Read-Only) · {} · {} tables",
                                            sql_prev.rel_path,
                                            sql_prev.tables.len()
                                        )),
                                )
                                .child(
                                    Button::new("sqlite-ai-schema-btn")
                                        .secondary()
                                        .xsmall()
                                        .disabled(self.is_executing)
                                        .child(self.tr("AI 分析结构", "Analyze Schema"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ask_ai_about_sqlite_schema_action(cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .children(sql_prev.tables.iter().enumerate().map(|(tidx, tbl)| {
                                    let tname = tbl.name.clone();
                                    let active = sql_prev.active_table.as_deref() == Some(tbl.name.as_str());
                                    Button::new(format!("sql-tbl-{tidx}"))
                                        .ghost()
                                        .xsmall()
                                        .selected(active)
                                        .child(if tbl.row_count > file_browser::SQLITE_ROW_COUNT_CAP {
                                            format!("{} (100k+)", tbl.name)
                                        } else {
                                            format!("{} ({})", tbl.name, tbl.row_count)
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.preview_sqlite_table_action(tname.clone(), window, cx);
                                        }))
                                })),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .child(div().flex_1().child(Input::new(&self.dev_tools.sqlite_sql_input).h(px(26.))))
                                .child(
                                    Button::new("sqlite-run-btn")
                                        .primary()
                                        .xsmall()
                                        .disabled(self.dev_tools.sqlite_busy)
                                        .child("SELECT")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.run_sqlite_query_action(cx);
                                        })),
                                ),
                        )
                        .when(!self.dev_tools.sqlite_query_error.is_empty(), |col| {
                            col.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(colors.workflow_error))
                                    .child(self.dev_tools.sqlite_query_error.clone()),
                            )
                        })
                        .child(
                            div()
                                .id("sqlite-rows-scroll")
                                .max_h(px(280.))
                                .overflow_y_scroll()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgb(colors.card_bg))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(10.5))
                                .v_flex()
                                .gap(px(2.))
                                .when(!sql_prev.columns.is_empty(), |box_el| {
                                    box_el.child(
                                        div()
                                            .font_semibold()
                                            .text_color(rgb(colors.link))
                                            .child(sql_prev.columns.join(" | ")),
                                    )
                                })
                                .children(sql_prev.rows.iter().map(|r| {
                                    div()
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(r.join(" | "))
                                })),
                        )
                        .into_any_element()
                } else if let Some(img_handle) = self.dev_tools.file_preview_image.clone() {
                    let meta_lbl = self
                        .dev_tools.file_preview_image_meta
                        .as_ref()
                        .map(|m| {
                            let dims = match (m.width, m.height) {
                                (Some(w), Some(h)) => format!("{w}×{h}"),
                                _ => "?".into(),
                            };
                            format!(
                                "{} · {} · {:.1} KB",
                                m.format,
                                dims,
                                m.byte_size as f64 / 1024.0
                            )
                        })
                        .unwrap_or_else(|| rel_file.clone());
                    div()
                        .id("file-image-preview-body")
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgba(colors.card_user_bg))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(rgba(colors.foreground_subtle))
                                        .child(meta_lbl),
                                )
                                .child(
                                    Button::new("attach-preview-image-btn")
                                        .secondary()
                                        .xsmall()
                                        .child(self.tr("附加到提示词", "Attach to Prompt"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.attach_preview_image_to_prompt_action(cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .p_2()
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgba(colors.card_border))
                                .bg(rgb(colors.card_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    gpui_kit::img(img_handle)
                                        .max_h(px(300.))
                                        .max_w_full()
                                        .object_fit(gpui_kit::ObjectFit::Contain)
                                        .rounded(px(4.)),
                                ),
                        )
                        .into_any_element()
                } else if let Some(tab) = self
                    .dev_tools.file_preview_tabular
                    .as_ref()
                    .filter(|_| !self.dev_tools.file_tabular_raw_mode)
                {
                    let filter_q = self.dev_tools.file_tabular_filter_input.read(cx).value().to_string();
                    let tab_ptr = tab as *const file_browser::TabularFilePreview as usize;
                    let tab_rows_len = tab.rows.len();
                    let (match_count, cached_indices) = {
                        let mut cache = self.caches.tabular_filter_cache.borrow_mut();
                        if let Some((c_ptr, c_len, c_q, c_cnt, c_idx)) = cache.as_ref() {
                            if *c_ptr == tab_ptr && *c_len == tab_rows_len && *c_q == filter_q {
                                (*c_cnt, c_idx.clone())
                            } else {
                                let filtered_rows = file_browser::filter_tabular_rows(tab, &filter_q);
                                let cnt = filtered_rows.len();
                                let idx = std::sync::Arc::new(
                                    filtered_rows.into_iter().take(80).map(|(ridx, _)| ridx).collect::<Vec<usize>>(),
                                );
                                *cache =
                                    Some((tab_ptr, tab_rows_len, filter_q.clone(), cnt, idx.clone()));
                                (cnt, idx)
                            }
                        } else {
                            let filtered_rows = file_browser::filter_tabular_rows(tab, &filter_q);
                            let cnt = filtered_rows.len();
                            let idx = std::sync::Arc::new(
                                filtered_rows.into_iter().take(80).map(|(ridx, _)| ridx).collect::<Vec<usize>>(),
                            );
                            *cache =
                                Some((tab_ptr, tab_rows_len, filter_q.clone(), cnt, idx.clone()));
                            (cnt, idx)
                        }
                    };
                    let fmt_label = &tab.format;
                    let total_rows = tab.total_rows;
                    let header_count = tab.headers.len();
                    let header_text = tab
                        .headers
                        .iter()
                        .take(10)
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(" | ");
                    div()
                        .id("tabular-preview-body")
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
                                .flex_wrap()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_semibold()
                                        .child(format!(
                                            "{fmt_label} · {match_count}/{total_rows} rows · {header_count} cols"
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("tabular-raw-toggle-btn")
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("原文视图", "Raw"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.dev_tools.file_tabular_raw_mode = true;
                                                    this.notify_review(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("tabular-ai-analyze-btn")
                                                .secondary()
                                                .xsmall()
                                                .disabled(self.is_executing)
                                                .child(self.tr("AI 分析数据", "Analyze Data"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ask_ai_analyze_tabular_file_action(cx);
                                                })),
                                        ),
                                ),
                        )
                        .when(tab.sheets.len() > 1, |col| {
                            let active_sh = tab.active_sheet.clone().unwrap_or_default();
                            let sheet_list = tab.sheets.clone();
                            col.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(4.))
                                    .children(sheet_list.into_iter().enumerate().map(
                                        |(sidx, sh_name)| {
                                            let selected = sh_name == active_sh;
                                            let target_sh = sh_name.clone();
                                            Button::new(format!("xlsx-sheet-tab-{sidx}"))
                                                .ghost()
                                                .xsmall()
                                                .selected(selected)
                                                .child(sh_name)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.select_xlsx_preview_sheet(
                                                        target_sh.clone(),
                                                        cx,
                                                    );
                                                }))
                                        },
                                    )),
                            )
                        })
                        .child(Input::new(&self.dev_tools.file_tabular_filter_input).h(px(26.)))
                        .child(
                            div()
                                .id("file-tabular-preview-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgb(colors.card_bg))
                                .border_1()
                                .border_color(rgba(colors.card_border))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(10.5))
                                .v_flex()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .pb(px(3.))
                                        .border_b_1()
                                        .border_color(rgba(colors.card_border))
                                        .font_semibold()
                                        .text_color(rgb(colors.link))
                                        .child(header_text),
                                )
                                .children(cached_indices.iter().filter_map(|&ridx| {
                                    tab.rows.get(ridx).map(|row| {
                                        let row_text = row
                                            .iter()
                                            .take(10)
                                            .map(String::as_str)
                                            .collect::<Vec<_>>()
                                            .join(" | ");
                                        div()
                                            .h_flex()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .w(px(34.))
                                                    .text_color(rgba(colors.foreground_subtlest))
                                                    .child(format!("#{}", ridx + 1)),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(rgba(colors.foreground_subtle))
                                                    .child(row_text),
                                            )
                                    })
                                })),
                        )
                        .into_any_element()
                } else if let Some(md_blocks) = self
                    .dev_tools.file_preview_markdown
                    .as_ref()
                    .filter(|_| !self.dev_tools.file_markdown_raw_mode)
                {
                    div()
                        .id("file-markdown-preview-scroll")
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_3()
                        .gap(px(6.))
                        .children(md_blocks.iter().map(|blk| match blk {
                            file_browser::MarkdownPreviewBlock::Heading { level, text } => {
                                let sz = match level {
                                    1 => 17.,
                                    2 => 15.,
                                    3 => 13.5,
                                    _ => 12.5,
                                };
                                div()
                                    .pt(px(4.))
                                    .text_size(px(sz))
                                    .font_semibold()
                                    .text_color(rgb(colors.text_primary))
                                    .child(text.clone())
                                    .into_any_element()
                            }
                            file_browser::MarkdownPreviewBlock::Paragraph(text) => div()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(rgb(colors.text_primary))
                                .child(text.clone())
                                .into_any_element(),
                            file_browser::MarkdownPreviewBlock::CodeBlock { lang, code } => div()
                                .p_2()
                                .rounded(px(6.))
                                .bg(rgb(colors.card_bg))
                                .border_1()
                                .border_color(rgba(colors.card_border))
                                .v_flex()
                                .gap(px(2.))
                                .when(!lang.is_empty(), |b| {
                                    b.child(
                                        div()
                                            .text_size(px(9.5))
                                            .text_color(rgba(colors.foreground_subtle))
                                            .child(lang.clone()),
                                    )
                                })
                                .child(
                                    div()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_size(px(11.))
                                        .text_color(rgb(colors.text_primary))
                                        .child(code.clone()),
                                )
                                .into_any_element(),
                            file_browser::MarkdownPreviewBlock::ListItem(text) => div()
                                .pl_2()
                                .text_size(px(12.))
                                .text_color(rgb(colors.text_primary))
                                .child(format!("• {text}"))
                                .into_any_element(),
                            file_browser::MarkdownPreviewBlock::TaskItem { checked, text } => div()
                                .pl_2()
                                .text_size(px(12.))
                                .text_color(if *checked {
                                    rgb(colors.accent_green)
                                } else {
                                    rgb(colors.text_primary)
                                })
                                .child(format!("{} {text}", if *checked { "[✓]" } else { "[ ]" }))
                                .into_any_element(),
                            file_browser::MarkdownPreviewBlock::Quote(text) => div()
                                .pl_2()
                                .border_l_2()
                                .border_color(rgb(colors.link))
                                .text_size(px(11.5))
                                .text_color(rgba(colors.foreground_subtle))
                                .child(text.clone())
                                .into_any_element(),
                            file_browser::MarkdownPreviewBlock::Divider => div()
                                .h(px(1.))
                                .w_full()
                                .bg(rgba(colors.card_border))
                                .into_any_element(),
                        }))
                        .into_any_element()
                } else if self.ws_ops.preview_edit_mode {
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .p_2()
                        .gap_2()
                        .child(div().flex_1().min_h_0().child(Textarea::new(&self.ws_ops.preview_edit_input)))
                        .child(
                            div()
                                .h_flex()
                                .justify_end()
                                .gap(px(6.))
                                .child(
                                    Button::new("revert-preview-edit-btn")
                                        .ghost()
                                        .small()
                                        .child(self.tr("还原", "Revert"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.revert_preview_file_edit(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("save-preview-edit-btn")
                                        .primary()
                                        .small()
                                        .child(self.tr("保存修改", "Save File"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_preview_file_edit(cx);
                                        })),
                                ),
                        )
                        .into_any_element()
                } else {
                    let line_count = cached_lines.len();
                    let app_entity = cx.entity();
                    let text_primary = colors.text_primary;
                    let subtlest = colors.foreground_subtlest;
                    let sel_bg = colors.card_user_bg;
                    let mono_font = cx.theme().mono_font_family.clone();
                    let lines_for_list = cached_lines.clone();
                    gpui::uniform_list("file-preview-lines", line_count, move |range, _window, _cx| {
                        range
                            .map(|idx| {
                                let ln = idx + 1;
                                let is_sel =
                                    lo.zip(hi).is_some_and(|(a, b)| ln >= a.min(b) && ln <= a.max(b));
                                let styled = &lines_for_list[idx];
                                let app_row = app_entity.clone();
                                div()
                                    .id(format!("fp-line-{ln}"))
                                    .h(px(17.))
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .px_1()
                                    .rounded(px(3.))
                                    .when(is_sel, |row| row.bg(rgba(sel_bg)))
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| {
                                        app_row.update(cx, |this, cx| {
                                            this.select_preview_line(ln, cx);
                                        });
                                    })
                                    .child(
                                        div()
                                            .w(px(30.))
                                            .flex_shrink_0()
                                            .text_color(rgba(subtlest))
                                            .child(format!("{ln:>3}")),
                                    )
                                    .child(render_cached_styled_line(styled, text_primary, false))
                                    .into_any_element()
                            })
                            .collect::<Vec<_>>()
                    })
                    .flex_1()
                    .min_h_0()
                    .h_full()
                    .p_2()
                    .font_family(mono_font)
                    .text_size(px(11.))
                    .line_height(px(17.))
                    .track_scroll(&self.scroll_ui.file_preview_scroll)
                    .into_any_element()
                })
                .into_any_element()
        } else {
            self.review_status_surface(
                colors,
                self.tr(
                    "从左侧选择文件进行语法高亮预览与片段引用",
                    "Select a file on the left to preview and cite lines",
                ),
                false,
            )
            .into_any_element()
        }
    }
}
