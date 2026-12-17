//! Persistent `RightPanelTab::Summary` Unified Side-Panel Tab.
//!
//! Organizes thread execution context into 4 filterable sections (`Plan`, `Sources`,
//! `Artifacts`, `Activity`) without ever references to `crate::workbench` (0 SCC cycles),
//! absorbing `workflow_pane`, `artifact_pane`, inline Memories management, and auto-saved
//! unfinished review/annotation comment drafts (`preferences.summary_comment_drafts`).

use super::*;

fn collect_session_sources_and_artifacts(messages: &[Message]) -> (Vec<String>, Vec<String>) {
    let mut sources = Vec::new();
    let mut artifacts = Vec::new();
    let mut seen_src = HashSet::new();
    let mut seen_art = HashSet::new();

    for msg in messages {
        if let Some(ref files) = msg.files {
            for f in files {
                let clean = f.trim().to_string();
                if !clean.is_empty() && seen_src.insert(clean.clone()) {
                    sources.push(clean);
                }
            }
        }
        for tok in msg.content.split_whitespace() {
            let clean = tok.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ')' | '(' | '`'));
            if (clean.starts_with("@doc:") || clean.starts_with("@mcp:"))
                && seen_src.insert(clean.to_string())
            {
                sources.push(clean.to_string());
            }
        }
        if let Some(ref calls) = msg.tool_calls {
            for call in calls {
                let path_arg = call
                    .arguments
                    .get("file_path")
                    .or_else(|| call.arguments.get("path"))
                    .or_else(|| call.arguments.get("output_path"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                match call.name.as_str() {
                    "read_file" | "view_file" | "grep_search" => {
                        if let Some(p) = path_arg {
                            if seen_src.insert(p.to_string()) {
                                sources.push(p.to_string());
                            }
                        }
                    }
                    "write_file" | "edit_file" | "multi_edit" | "office" | "generate_image" => {
                        if let Some(p) = path_arg {
                            if seen_art.insert(p.to_string()) {
                                artifacts.push(p.to_string());
                            }
                        }
                    }
                    "apply_patch" => {
                        if let Some(patch_txt) =
                            call.arguments.get("patch").and_then(|v| v.as_str())
                        {
                            for p in cnx_runtime::extract_patch_paths(patch_txt) {
                                if seen_art.insert(p.clone()) {
                                    artifacts.push(p);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    (sources, artifacts)
}

impl PiDesktopApp {
    pub(super) fn summary_panel_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.colors(cx);
        let is_zh = self.language == Language::Chinese;
        let filter = self.overlay_ui.summary_section_filter;
        let (sources, artifacts) = collect_session_sources_and_artifacts(&self.session.messages);
        let task_state = self.task_states.get(&self.session.id);

        let sections: [(u8, &str, &str); 6] = [
            (0, "全部", "All"),
            (1, "计划", "Plan"),
            (2, "来源与记忆", "Sources"),
            (3, "产物", "Artifacts"),
            (4, "活动与草稿", "Activity"),
            (5, "轨迹时间轴", "Trajectory"),
        ];

        div()
            .id("right-panel-summary-body")
            .size_full()
            .v_flex()
            .bg(colors.panel_surface)
            .child(
                div()
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .border_b_1()
                    .border_color(colors.border_subtle)
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .children(sections.into_iter().map(|(code, zh, en)| {
                        Button::new(("summary-sec-pill", code as usize))
                            .ghost()
                            .xsmall()
                            .selected(filter == code)
                            .child(if is_zh { zh } else { en })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.overlay_ui.summary_section_filter = code;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .id("right-panel-summary-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .v_flex()
                    .gap_3()
                    .child(
                        self.render_summary_handoff_and_budget_bar(&sources, &artifacts, is_zh, cx),
                    )
                    .when(filter == 0 || filter == 1, |col| {
                        col.child(self.render_summary_plan_section(task_state, is_zh, cx))
                    })
                    .when(filter == 0 || filter == 2, |col| {
                        col.child(self.render_summary_sources_and_memories(&sources, is_zh, cx))
                    })
                    .when(filter == 0 || filter == 3, |col| {
                        col.child(self.render_summary_artifacts_section(&artifacts, is_zh, cx))
                    })
                    .when(filter == 0 || filter == 4, |col| {
                        col.child(self.render_summary_activity_and_drafts(is_zh, cx))
                    })
                    .when(filter == 0 || filter == 5, |col| {
                        col.child(self.render_summary_trajectory_section(is_zh, cx))
                    }),
            )
            .into_any_element()
    }

    fn render_summary_plan_section(
        &self,
        task_state: Option<&task_state::TaskState>,
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let todos: Vec<(bool, String)> = task_state
            .and_then(|s| s.goal.as_ref())
            .map(|g| {
                vec![(
                    g.status == "completed",
                    format!("{} ({} #{})", g.objective, g.status, g.iteration),
                )]
            })
            .unwrap_or_default();
        let workflows = task_state.map(|s| s.workflows.as_slice()).unwrap_or(&[]);

        div()
            .p_2p5()
            .rounded(px(10.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border_subtle)
            .v_flex()
            .gap_1p5()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(self.ui_px(12.))
                            .font_semibold()
                            .text_color(colors.text)
                            .child(if is_zh {
                                "执行计划与子代理 (Plan)"
                            } else {
                                "Plan & Workflows"
                            }),
                    )
                    .when(self.workflow_pane.is_some(), |d| {
                        d.child(
                            Button::new("summary-clear-wf-inspector")
                                .ghost()
                                .xsmall()
                                .child(if is_zh {
                                    "收起子代理详情"
                                } else {
                                    "Collapse Inspector"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.workflow_pane = None;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(
                todos.is_empty() && workflows.is_empty() && self.workflow_pane.is_none(),
                |col| {
                    col.child(
                        div()
                            .text_size(self.ui_px(11.5))
                            .text_color(colors.text_muted)
                            .child(if is_zh {
                                "当前会话暂无步骤清单或并行子代理任务。"
                            } else {
                                "No active plan steps or delegated subagents in this thread."
                            }),
                    )
                },
            )
            .children(todos.iter().map(|(done, content)| {
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .text_size(self.ui_px(12.))
                    .text_color(if *done {
                        colors.text_muted
                    } else {
                        colors.text
                    })
                    .child(if *done { "✓" } else { "○" })
                    .child(content.clone())
            }))
            .children(workflows.iter().enumerate().map(|(idx, wf)| {
                let wf_id = wf.id.clone();
                div()
                    .id(("summary-wf-row", idx))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .bg(colors.panel_surface)
                    .hover(|s| s.bg(colors.hover_row))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .text_size(self.ui_px(11.5))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let sid = this.session.id.clone();
                        this.open_workflow_pane(&sid, &wf_id, None, window, cx);
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_color(colors.text)
                            .child(wf.title.clone()),
                    )
                    .child(
                        div()
                            .text_color(colors.link)
                            .child(format!("{:?}", wf.status)),
                    )
            }))
            .when(self.workflow_pane.is_some(), |col| {
                let tc = self.active_theme_colors(cx);
                col.child(
                    div()
                        .h(px(280.))
                        .w_full()
                        .overflow_hidden()
                        .child(self.workflow_pane_view(&tc, cx)),
                )
            })
            .into_any_element()
    }

    fn render_summary_sources_and_memories(
        &self,
        sources: &[String],
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let ws_key = self.workspace_dir.to_string_lossy();
        let relevant_memories: Vec<&cnx_runtime::MemoryItem> = self
            .sync_remote
            .local_memories
            .iter()
            .filter(|m| {
                m.workspace_key.is_none()
                    || m.workspace_key.as_deref() == Some(ws_key.as_ref())
                    || m.pinned
            })
            .take(12)
            .collect();

        div()
            .p_2p5()
            .rounded(px(10.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border_subtle)
            .v_flex()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(self.ui_px(12.))
                            .font_semibold()
                            .text_color(colors.text)
                            .child(if is_zh {
                                format!(
                                    "上下文来源 ({}) 与长期记忆 ({})",
                                    sources.len(),
                                    relevant_memories.len()
                                )
                            } else {
                                format!(
                                    "Sources ({}) & Memories ({})",
                                    sources.len(),
                                    relevant_memories.len()
                                )
                            }),
                    )
                    .child(
                        Button::new("summary-open-memories-settings")
                            .ghost()
                            .xsmall()
                            .child(if is_zh { "全部记忆" } else { "Manage" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_ui.show_settings = true;
                                this.settings_ui.settings_section =
                                    crate::ui_primitives::SettingsSection::Subagents;
                                cx.notify();
                            })),
                    ),
            )
            .when(!sources.is_empty(), |col| {
                col.child(div().h_flex().flex_wrap().gap_1().children(
                    sources.iter().take(16).enumerate().map(|(idx, src)| {
                        let s_clone = src.clone();
                        let is_file = !s_clone.starts_with('@');
                        div()
                            .id(("summary-src-chip", idx))
                            .when(is_file, |d| d.cursor_pointer())
                            .px_2()
                            .py(px(2.))
                            .rounded(px(6.))
                            .bg(colors.panel_surface)
                            .border_1()
                            .border_color(colors.border_subtle)
                            .hover(|s| s.bg(colors.hover_row))
                            .text_size(self.ui_px(11.))
                            .text_color(colors.text)
                            .when(is_file, |d| {
                                d.on_click(cx.listener(move |this, _, _, cx| {
                                    this.overlay_ui.right_panel_tab = RightPanelTab::Files;
                                    this.open_file_preview(s_clone.clone(), cx);
                                }))
                            })
                            .child(src.clone())
                    }),
                ))
            })
            .when(!relevant_memories.is_empty(), |col| {
                col.child(div().v_flex().gap_1().children(
                    relevant_memories.into_iter().enumerate().map(|(idx, mem)| {
                        let mem_id_pin = mem.id.clone();
                        let mem_id_scope = mem.id.clone();
                        let mem_id_del = mem.id.clone();
                        let is_ws = mem.workspace_key.is_some();
                        div()
                            .id(("summary-mem-item", idx))
                            .p_2()
                            .rounded(px(7.))
                            .bg(colors.panel_surface)
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(self.ui_px(11.5))
                                            .font_medium()
                                            .text_color(colors.text)
                                            .child(mem.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap_0p5()
                                            .child(
                                                Button::new(("sum-mem-pin", idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(mem.pinned)
                                                    .child(if mem.pinned { "★" } else { "☆" })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.inline_toggle_memory_pin_action(
                                                                &mem_id_pin,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new(("sum-mem-scope", idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(if is_ws { "WS" } else { "Global" })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.inline_toggle_memory_scope_action(
                                                                &mem_id_scope,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new(("sum-mem-del", idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(Glyph::Trash)
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.inline_delete_memory_action(
                                                                &mem_id_del,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_px(11.))
                                    .text_color(colors.text_muted)
                                    .line_clamp(2)
                                    .child(mem.content.clone()),
                            )
                    }),
                ))
            })
            .into_any_element()
    }

    fn render_summary_artifacts_section(
        &self,
        artifacts: &[String],
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        div()
            .p_2p5()
            .rounded(px(10.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border_subtle)
            .v_flex()
            .gap_2()
            .child(
                div()
                    .text_size(self.ui_px(12.))
                    .font_semibold()
                    .text_color(colors.text)
                    .child(if is_zh {
                        format!("交付产物与纯原生预览 ({})", artifacts.len())
                    } else {
                        format!("Artifacts & Native Preview ({})", artifacts.len())
                    }),
            )
            .when(artifacts.is_empty() && self.artifact_pane.is_none(), |col| {
                col.child(
                    div()
                        .text_size(self.ui_px(11.5))
                        .text_color(colors.text_muted)
                        .child(if is_zh {
                            "本轮尚未创建或修改产物文件（支持 PDF / PPTX / DOCX / XLSX / CSV / HTML / SVG 纯 GPUI 预览）。"
                        } else {
                            "No artifacts created or modified yet (supports pure-GPUI PDF / Office / CSV / HTML / SVG preview)."
                        }),
                )
            })
            .children(artifacts.iter().enumerate().map(|(idx, path)| {
                let p_open = path.clone();
                div()
                    .id(("summary-art-row", idx))
                    .cursor_pointer()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(7.))
                    .bg(colors.panel_surface)
                    .hover(|s| s.bg(colors.hover_row))
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.overlay_ui.right_panel_tab = RightPanelTab::Files;
                        this.open_file_preview(p_open.clone(), cx);
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(self.ui_px(11.5))
                            .text_color(colors.text)
                            .child(path.clone()),
                    )
                    .child(
                        div()
                            .text_size(self.ui_px(10.5))
                            .text_color(colors.link)
                            .child(if is_zh { "原生预览" } else { "Preview" }),
                    )
            }))
            .when_some(self.artifact_pane.as_ref(), |col, art| {
                let show_code = self.artifact_view_mode == ArtifactViewMode::Code;
                let copy_txt = art.content.clone();
                let save_id = art.id.clone();
                let save_kind = art.kind.clone();
                let save_txt = art.content.clone();
                col.child(
                    div()
                        .p_2p5()
                        .rounded(px(8.))
                        .bg(colors.panel_surface)
                        .border_1()
                        .border_color(colors.border_subtle)
                        .v_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_size(self.ui_px(12.))
                                        .font_semibold()
                                        .text_color(colors.text)
                                        .child(format!("{} ({})", art.title, art.kind)),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            Button::new("sum-art-copy")
                                                .ghost()
                                                .xsmall()
                                                .child(if is_zh { "复制" } else { "Copy" })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            copy_txt.clone(),
                                                        ),
                                                    );
                                                    this.status_message = this
                                                        .tr("已复制检视内容", "Copied inspector content")
                                                        .into();
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("sum-art-save-ws")
                                                .ghost()
                                                .xsmall()
                                                .child(if is_zh { "存盘" } else { "Save" })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.save_inspector_artifact_to_workspace(
                                                        &save_id, &save_kind, &save_txt, cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new("sum-art-toggle-code")
                                                .ghost()
                                                .xsmall()
                                                .child(if show_code {
                                                    if is_zh { "结构化" } else { "Structured" }
                                                } else if is_zh {
                                                    "源码"
                                                } else {
                                                    "Source"
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.artifact_view_mode =
                                                        match this.artifact_view_mode {
                                                            ArtifactViewMode::Preview => {
                                                                ArtifactViewMode::Code
                                                            }
                                                            ArtifactViewMode::Code => {
                                                                ArtifactViewMode::Preview
                                                            }
                                                        };
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("sum-art-close")
                                                .ghost()
                                                .xsmall()
                                                .icon(Glyph::X)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.artifact_visible = false;
                                                    this.artifact_pane = None;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .child(if show_code {
                            div()
                                .id("sum-art-raw-code-scroll")
                                .max_h(px(420.))
                                .overflow_y_scroll()
                                .p_2()
                                .rounded(px(6.))
                                .bg(colors.surface)
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .text_size(self.ui_px(11.))
                                .text_color(colors.text)
                                .child(gpui_kit::base::SelectableText::new(
                                    format!("sum-art-raw-{}", art.id),
                                    art.content.chars().take(16_000).collect::<String>(),
                                ))
                                .into_any_element()
                        } else {
                            self.render_pure_gpui_structured_inspector_card(art, is_zh, cx)
                        }),
                )
            })
            .into_any_element()
    }

    pub(crate) fn open_side_inspector_artifact(
        &mut self,
        id: String,
        title: String,
        kind: String,
        content: String,
        cx: &mut Context<Self>,
    ) {
        self.artifact_pane = Some(crate::ArtifactPaneState {
            id,
            title,
            kind,
            content,
        });
        self.artifact_visible = true;
        self.artifact_view_mode = ArtifactViewMode::Preview;
        self.workflow_pane = None;
        self.review_ui.review_visible = true;
        self.overlay_ui.right_panel_tab = RightPanelTab::Summary;
        self.overlay_ui.summary_section_filter = 3;
        cx.notify();
    }

    pub(crate) fn save_inspector_artifact_to_workspace(
        &mut self,
        id: &str,
        kind: &str,
        content: &str,
        cx: &mut Context<Self>,
    ) {
        let ext = match kind.to_ascii_lowercase().as_str() {
            "json" | "replay_fixture" | "fixture" => "json",
            "markdown" | "md" => "md",
            "html" | "html5" => "html",
            "svg" => "svg",
            _ => "txt",
        };
        let safe_stem: String = id
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                    ch
                } else {
                    '_'
                }
            })
            .take(48)
            .collect();
        let stem = if safe_stem.trim_matches('_').is_empty() {
            "artifact"
        } else {
            safe_stem.trim_matches('_')
        };
        let dir = self.active_workspace_dir().join(".codex").join("artifacts");
        if std::fs::create_dir_all(&dir).is_ok() {
            let out_path = dir.join(format!("{stem}.{ext}"));
            if std::fs::write(&out_path, content.as_bytes()).is_ok() {
                self.status_message = if self.language == Language::Chinese {
                    format!("已保存检视产物至 {}", out_path.display())
                } else {
                    format!("Saved artifact to {}", out_path.display())
                };
            }
        }
        cx.notify();
    }

    pub(crate) fn render_pure_gpui_structured_inspector_card(
        &self,
        art: &crate::ArtifactPaneState,
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind_lc = art.kind.to_ascii_lowercase();
        if matches!(
            kind_lc.as_str(),
            "html" | "html5" | "svg" | "canvas" | "web"
        ) {
            let semantic = file_browser::parse_html_or_svg_preview(None, &art.title, &art.content);
            return self.render_pure_gpui_html_svg_card(&semantic, None, cx);
        }

        let colors = self.colors(cx);
        let trimmed = art.content.trim();
        let line_count = art.content.lines().count().max(1);
        let byte_len = art.content.len();

        let meta_bar = div()
            .h_flex()
            .items_center()
            .justify_between()
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(colors.surface)
            .text_size(self.ui_px(10.5))
            .text_color(colors.text_muted)
            .child(format!(
                "{} · {} {} · {} B",
                art.kind.to_uppercase(),
                line_count,
                if is_zh { "行" } else { "lines" },
                byte_len
            ))
            .child(if is_zh {
                "Pure-GPUI 原生检视"
            } else {
                "Pure-GPUI Inspector"
            });

        if let Ok(json_val) = serde_json::from_str::<serde_json::Value>(trimmed) {
            let mut rows: Vec<AnyElement> = Vec::new();
            match &json_val {
                serde_json::Value::Object(map) => {
                    for (k, v) in map.iter().take(24) {
                        let summary_val = match v {
                            serde_json::Value::Null => "null".to_string(),
                            serde_json::Value::Bool(b) => b.to_string(),
                            serde_json::Value::Number(n) => n.to_string(),
                            serde_json::Value::String(s) => s.chars().take(180).collect(),
                            serde_json::Value::Array(arr) => {
                                format!("[Array · {} items]", arr.len())
                            }
                            serde_json::Value::Object(sub) => {
                                format!("{{Object · {} keys}}", sub.len())
                            }
                        };
                        rows.push(
                            div()
                                .px_2()
                                .py_1()
                                .rounded(px(6.))
                                .bg(colors.surface)
                                .h_flex()
                                .items_start()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                        .text_size(self.ui_px(11.))
                                        .font_semibold()
                                        .text_color(colors.link)
                                        .child(k.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                        .text_size(self.ui_px(11.))
                                        .text_color(colors.text)
                                        .child(summary_val),
                                )
                                .into_any_element(),
                        );
                    }
                }
                serde_json::Value::Array(arr) => {
                    for (idx, item) in arr.iter().take(16).enumerate() {
                        let one_line = serde_json::to_string(item)
                            .unwrap_or_default()
                            .chars()
                            .take(180)
                            .collect::<String>();
                        rows.push(
                            div()
                                .px_2()
                                .py_1()
                                .rounded(px(6.))
                                .bg(colors.surface)
                                .h_flex()
                                .items_start()
                                .gap_2()
                                .child(
                                    div()
                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                        .text_size(self.ui_px(10.5))
                                        .text_color(colors.text_muted)
                                        .child(format!("#{idx}")),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                        .text_size(self.ui_px(11.))
                                        .text_color(colors.text)
                                        .child(one_line),
                                )
                                .into_any_element(),
                        );
                    }
                }
                other => {
                    rows.push(
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .bg(colors.surface)
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(self.ui_px(11.))
                            .text_color(colors.text)
                            .child(other.to_string())
                            .into_any_element(),
                    );
                }
            }
            let pretty = serde_json::to_string_pretty(&json_val)
                .unwrap_or_else(|_| trimmed.to_string())
                .chars()
                .take(12_000)
                .collect::<String>();
            return div()
                .id(SharedString::from(format!("sum-art-json-{}", art.id)))
                .max_h(px(440.))
                .overflow_y_scroll()
                .v_flex()
                .gap_1p5()
                .child(meta_bar)
                .children(rows)
                .child(
                    div()
                        .p_2()
                        .rounded(px(6.))
                        .bg(colors.surface)
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(self.ui_px(10.5))
                        .text_color(colors.text_muted)
                        .child(gpui_kit::base::SelectableText::new(
                            format!("sum-art-json-pretty-{}", art.id),
                            pretty,
                        )),
                )
                .into_any_element();
        }

        let mut blocks: Vec<AnyElement> = Vec::new();
        let mut in_fence = false;
        let mut fence_buf = String::new();
        for (lidx, raw_line) in art.content.lines().take(220).enumerate() {
            let line = raw_line.trim_end();
            if line.trim_start().starts_with("```") {
                if in_fence {
                    let code_txt = std::mem::take(&mut fence_buf);
                    blocks.push(
                        div()
                            .p_2()
                            .rounded(px(6.))
                            .bg(colors.surface)
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(self.ui_px(10.5))
                            .text_color(colors.text)
                            .child(code_txt)
                            .into_any_element(),
                    );
                    in_fence = false;
                } else {
                    in_fence = true;
                }
                continue;
            }
            if in_fence {
                if !fence_buf.is_empty() {
                    fence_buf.push('\n');
                }
                fence_buf.push_str(line);
                continue;
            }
            if line.trim().is_empty() {
                continue;
            }
            if let Some(h) = line
                .strip_prefix("### ")
                .or_else(|| line.strip_prefix("## "))
                .or_else(|| line.strip_prefix("# "))
            {
                blocks.push(
                    div()
                        .pt_1()
                        .text_size(self.ui_px(12.))
                        .font_semibold()
                        .text_color(colors.text)
                        .child(h.trim().to_string())
                        .into_any_element(),
                );
            } else if let Some(b) = line
                .trim_start()
                .strip_prefix("- ")
                .or_else(|| line.trim_start().strip_prefix("* "))
            {
                blocks.push(
                    div()
                        .h_flex()
                        .items_start()
                        .gap_1p5()
                        .text_size(self.ui_px(11.5))
                        .text_color(colors.text)
                        .child("•")
                        .child(div().min_w_0().flex_1().child(b.to_string()))
                        .into_any_element(),
                );
            } else {
                blocks.push(
                    div()
                        .id(("sum-art-md-ln", lidx))
                        .text_size(self.ui_px(11.5))
                        .text_color(colors.text)
                        .child(line.to_string())
                        .into_any_element(),
                );
            }
        }
        if !fence_buf.is_empty() {
            blocks.push(
                div()
                    .p_2()
                    .rounded(px(6.))
                    .bg(colors.surface)
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(self.ui_px(10.5))
                    .text_color(colors.text)
                    .child(fence_buf)
                    .into_any_element(),
            );
        }

        div()
            .id(SharedString::from(format!("sum-art-doc-{}", art.id)))
            .max_h(px(440.))
            .overflow_y_scroll()
            .v_flex()
            .gap_1p5()
            .child(meta_bar)
            .children(blocks)
            .into_any_element()
    }

    fn render_summary_activity_and_drafts(
        &self,
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let draft_val = self
            .overlay_ui
            .summary_draft_input
            .read(cx)
            .value()
            .to_string();

        div()
            .p_2p5()
            .rounded(px(10.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border_subtle)
            .v_flex()
            .gap_2()
            .child(
                div()
                    .text_size(self.ui_px(12.))
                    .font_semibold()
                    .text_color(colors.text)
                    .child(if is_zh {
                        "未发送评审草稿与最近活动 (Activity)"
                    } else {
                        "Auto-Saved Review Draft & Activity"
                    }),
            )
            .child(
                div()
                    .v_flex()
                    .gap_1p5()
                    .child(Input::new(&self.overlay_ui.summary_draft_input).small())
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(self.ui_px(10.5))
                                    .text_color(colors.text_muted)
                                    .child(if is_zh {
                                        "草稿按会话自动持久化，切屏或重启不丢失"
                                    } else {
                                        "Auto-persisted per thread across restarts"
                                    }),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("sum-save-draft-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(if is_zh { "保存" } else { "Save" })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_summary_comment_draft_action(cx);
                                            })),
                                    )
                                    .when(!draft_val.trim().is_empty(), |row| {
                                        row.child(
                                            Button::new("sum-send-draft-to-chat")
                                                .ghost()
                                                .xsmall()
                                                .child(if is_zh {
                                                    "填入输入框"
                                                } else {
                                                    "To Composer"
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.promote_summary_draft_to_composer_action(
                                                        window, cx,
                                                    );
                                                })),
                                        )
                                    }),
                            ),
                    ),
            )
            .children(
                self.activity
                    .activity_events
                    .iter()
                    .rev()
                    .take(8)
                    .map(|ev| {
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .bg(colors.panel_surface)
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(self.ui_px(11.5))
                                    .font_medium()
                                    .text_color(colors.text)
                                    .child(ev.title.clone()),
                            )
                            .when(!ev.detail.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(self.ui_px(10.5))
                                        .text_color(colors.text_muted)
                                        .truncate()
                                        .child(ev.detail.clone()),
                                )
                            })
                    }),
            )
            .into_any_element()
    }
}
