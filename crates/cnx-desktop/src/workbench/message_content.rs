use super::*;

impl PiDesktopApp {
    #[cfg(feature = "nsh-ui")]
    pub(super) fn render_nsh_ui_tool_card(
        &self,
        message_id: &str,
        ui: &cnx_runtime::tools::nsh_ui::NshUiToolOutput,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui_id = ui.id.clone();
        let ui_title = ui.title.clone();
        let ui_tsx = ui.tsx.clone();
        let ui_compiled = ui.compiled_js.clone();
        let copy_tsx = ui_tsx.clone();
        let copy_label = self.tr("复制 TSX", "Copy TSX").to_string();
        let sidebar_label = self.tr("侧栏预览", "Sidebar").to_string();

        let header = div()
            .w_full()
            .h_flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_2()
            .bg(rgba(c.card_user_bg))
            .border_b_1()
            .border_color(rgba(c.card_border))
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
                            .bg(rgba(c.hover))
                            .text_size(px(10.))
                            .font_semibold()
                            .text_color(rgb(c.link))
                            .child("NSH"),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(13.))
                            .font_medium()
                            .text_color(rgb(c.text_primary))
                            .child(ui_title.clone()),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(11.))
                            .text_color(rgba(c.foreground_subtle))
                            .child(format!("{} nodes · {:.0}ms", ui.node_count, ui.compile_ms)),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new(format!("nsh-copy-{message_id}"))
                            .accessibility_label(copy_label.clone())
                            .h(px(24.))
                            .rounded(px(6.))
                            .px_2()
                            .ghost()
                            .child(div().text_size(px(11.)).child(copy_label))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    copy_tsx.clone(),
                                ));
                                this.status_message = this
                                    .tr("已复制 NSH TSX 源码", "Copied NSH TSX source")
                                    .into();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(format!("nsh-sidebar-{message_id}"))
                            .accessibility_label(sidebar_label.clone())
                            .h(px(24.))
                            .rounded(px(6.))
                            .px_2()
                            .secondary()
                            .child(div().text_size(px(11.)).child(sidebar_label))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.nsh_surfaces
                                    .borrow_mut()
                                    .remember_sidebar_bundle(&ui_id, &ui_compiled);
                                this.artifact_pane = Some(crate::ArtifactPaneState {
                                    id: ui_id.clone(),
                                    title: ui_title.clone(),
                                    kind: "nsh_ui".to_string(),
                                    content: ui_tsx.clone(),
                                });
                                this.artifact_visible = true;
                                this.artifact_view_mode = crate::ArtifactViewMode::Preview;
                                cx.notify();
                            })),
                    ),
            );

        let body: AnyElement = if ui.placement == "sidebar" {
            div()
                .w_full()
                .p_3()
                .text_size(self.ui_text(12.))
                .text_color(rgba(c.foreground_subtle))
                .child(self.tr(
                    "交互界面已在右侧栏打开，可点击右上角「侧栏预览」重新唤起。",
                    "Interactive NSH panel opened in the right sidebar. Click Sidebar above to reopen.",
                ))
                .into_any_element()
        } else {
            let surface_key = format!("inline:{message_id}:{}", ui.id);
            let nsh_view = self.nsh_surfaces.borrow_mut().get_or_create(
                &surface_key,
                &ui.compiled_js,
                window,
                cx,
            );
            div()
                .w_full()
                .h(px(ui.height_px as f32))
                .overflow_hidden()
                .child(nsh_view)
                .into_any_element()
        };

        div()
            .mt(px(6.))
            .mb(px(4.))
            .w_full()
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.panel_bg))
            .overflow_hidden()
            .v_flex()
            .child(header)
            .child(body)
            .into_any_element()
    }

    pub(super) fn render_assistant_content(
        &self,
        message_id: &str,
        text: &str,
        c: &ThemeColors,
        fade: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.render_assistant_content_with_meta(message_id, text, c, fade, cx)
            .0
    }

    pub(super) fn render_assistant_content_with_meta(
        &self,
        message_id: &str,
        text: &str,
        c: &ThemeColors,
        fade: bool,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, bool) {
        let cached_content = {
            use std::hash::{Hash, Hasher};
            let ws = self.active_workspace_dir();
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut hasher);
            ws.hash(&mut hasher);
            let content_hash = hasher.finish();
            let hit = self
                .caches
                .assistant_segment_cache
                .borrow()
                .get(message_id)
                .and_then(|(len, hash, cached)| {
                    (*len == text.len() && *hash == content_hash)
                        .then(|| std::sync::Arc::clone(cached))
                });
            if let Some(cached) = hit {
                cached
            } else {
                let parsed = std::sync::Arc::new(build_cached_assistant_content(text, &ws));
                let mut cache = self.caches.assistant_segment_cache.borrow_mut();
                upsert_assistant_segment_cache(
                    &mut cache,
                    message_id,
                    text.len(),
                    content_hash,
                    std::sync::Arc::clone(&parsed),
                );
                parsed
            }
        };
        let segments = &cached_content.segments;
        let font_size = f32::from(self.preferences.ui_font_size_px);
        let is_dark = Theme::global(cx).is_dark();
        let mut elements = Vec::new();

        for (idx, segment) in segments.iter().enumerate() {
            match segment {
                CachedAssistantSegment::MarkdownParts(parts) => {
                    for (part_idx, part) in parts.iter().enumerate() {
                        match part {
                            CachedMarkdownPart::Prose(prose) => {
                                let math_chunks = math_render::split_prose_and_math(prose);
                                for (m_idx, chunk) in math_chunks.into_iter().enumerate() {
                                    match chunk {
                                        math_render::ProseOrMathChunk::Prose(p_str) => {
                                            elements.push(
                                                assistant_markdown(
                                                    font_size,
                                                    format!(
                                                        "assistant-{message_id}-{idx}-{part_idx}-{m_idx}"
                                                    ),
                                                    p_str,
                                                    c,
                                                    fade && idx == 0 && part_idx == 0 && m_idx == 0,
                                                    cx,
                                                )
                                                .into_any_element(),
                                            );
                                        }
                                        math_render::ProseOrMathChunk::DisplayMath { raw } => {
                                            elements.push(self.render_display_math_block(
                                                format!(
                                                    "math-{message_id}-{idx}-{part_idx}-{m_idx}"
                                                ),
                                                &raw,
                                                font_size,
                                                c,
                                                cx,
                                            ));
                                        }
                                    }
                                }
                            }
                            CachedMarkdownPart::CodeBlock {
                                header_label,
                                fenced,
                                code,
                                file_path,
                                is_shell,
                                file_exists,
                            } => {
                                let copy_code = code.clone();
                                let open_rel = file_exists.then(|| file_path.clone()).flatten();
                                let apply_rel = file_path.clone();
                                let is_dark_cb = Theme::global(cx).is_dark();
                                let icon_hint: String = if let Some(ref fp) = file_path {
                                    fp.to_string()
                                } else {
                                    let lang = header_label.trim().to_ascii_lowercase();
                                    match lang.as_str() {
                                        "rust" | "rs" => "snippet.rs".into(),
                                        "typescript" | "ts" | "tsx" => "snippet.ts".into(),
                                        "javascript" | "js" | "jsx" => "snippet.js".into(),
                                        "python" | "py" => "snippet.py".into(),
                                        "go" | "golang" => "snippet.go".into(),
                                        "json" | "jsonc" => "snippet.json".into(),
                                        "toml" | "yaml" | "yml" => "snippet.toml".into(),
                                        "markdown" | "md" => "snippet.md".into(),
                                        "html" | "css" | "svg" => "snippet.html".into(),
                                        "bash" | "sh" | "zsh" | "shell" | "powershell" | "ps1" => {
                                            "snippet.sh".into()
                                        }
                                        "sql" => "snippet.sql".into(),
                                        _ => header_label.to_string(),
                                    }
                                };
                                elements.push(
                                    div()
                                        .my_1()
                                        .v_flex()
                                        .w_full()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .px_3()
                                                .py(px(5.))
                                                .rounded_t(px(8.))
                                                .border_1()
                                                .border_b_0()
                                                .border_color(rgba(c.card_border))
                                                .bg(rgba(c.card_user_bg))
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .child(crate::brand_icons::file_type_icon(
                                                            &icon_hint,
                                                            13.,
                                                            is_dark_cb,
                                                        ))
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(px(11.5))
                                                                .font_medium()
                                                                .text_color(rgba(c.foreground_subtle))
                                                                .child(header_label.clone()),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap(px(4.))
                                                        .when_some(open_rel, |row, rel| {
                                                            row.child(
                                                                Button::new(format!(
                                                                    "code-open-{message_id}-{idx}-{part_idx}"
                                                                ))
                                                                .ghost()
                                                                .xsmall()
                                                                .child(self.tr("打开文件", "Open"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.open_code_block_file(
                                                                            rel.to_string(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        })
                                                        .when_some(apply_rel, |row, rel| {
                                                            let code_for_diff = code.clone();
                                                            let rel_diff = rel.clone();
                                                            let code_for_apply = code.clone();
                                                            row.child(
                                                                Button::new(format!(
                                                                    "code-diff-{message_id}-{idx}-{part_idx}"
                                                                ))
                                                                .ghost()
                                                                .xsmall()
                                                                .tooltip(self.tr(
                                                                    "应用前预览与现有文件的 Diff",
                                                                    "Preview Diff before writing file",
                                                                ))
                                                                .child("Diff")
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.preview_code_block_apply_action(
                                                                            rel_diff.to_string(),
                                                                            code_for_diff.to_string(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                            .child(
                                                                Button::new(format!(
                                                                    "code-apply-{message_id}-{idx}-{part_idx}"
                                                                ))
                                                                .ghost()
                                                                .xsmall()
                                                                .tooltip(self.tr(
                                                                    "将此代码块写入工作区文件并刷新 Diff",
                                                                    "Write this code block to workspace file and refresh Diff",
                                                                ))
                                                                .child(self.tr("应用", "Apply"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.apply_code_block_to_file_action(
                                                                            rel.to_string(),
                                                                            code_for_apply.to_string(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        })
                                                        .when(*is_shell, |row| {
                                                            let run_code = code.clone();
                                                            row.child(
                                                                Button::new(format!(
                                                                    "code-run-{message_id}-{idx}-{part_idx}"
                                                                ))
                                                                .ghost()
                                                                .xsmall()
                                                                .child("Run ▶")
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.run_code_block_in_terminal(
                                                                            run_code.to_string(),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        })
                                                        .child({
                                                            let quote_code = code.clone();
                                                            let quote_lbl = header_label.clone();
                                                            let quote_origin = format!("{message_id}:code:{part_idx}");
                                                            Button::new(format!(
                                                                "code-quote-{message_id}-{idx}-{part_idx}"
                                                            ))
                                                            .ghost()
                                                            .xsmall()
                                                            .tooltip(self.tr(
                                                                "作为结构化引用芯片附加到输入框（不自动发送）",
                                                                "Attach as a removable quote chip to composer without sending",
                                                            ))
                                                            .child(self.tr("引用", "Quote"))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.attach_quote_chip(
                                                                        crate::widget_state_model::QuoteSourceKind::CodeBlock,
                                                                        quote_lbl.to_string(),
                                                                        quote_origin.clone(),
                                                                        None,
                                                                        quote_code.to_string(),
                                                                        Some(window),
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                        })
                                                        .child(
                                                            Button::new(format!(
                                                                "code-copy-{message_id}-{idx}-{part_idx}"
                                                            ))
                                                            .ghost()
                                                            .xsmall()
                                                            .child(self.tr("复制", "Copy"))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    cx.write_to_clipboard(
                                                                        gpui::ClipboardItem::new_string(
                                                                            copy_code.to_string(),
                                                                        ),
                                                                    );
                                                                    this.status_message = this
                                                                        .tr("已复制代码块", "Copied code block")
                                                                        .into();
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            assistant_markdown(
                                                f32::from(self.code_text_px()),
                                                format!(
                                                    "assistant-{message_id}-{idx}-code-{part_idx}"
                                                ),
                                                fenced.clone(),
                                                c,
                                                false,
                                                cx,
                                            ),
                                        )
                                        .into_any_element(),
                                );
                            }
                        }
                    }
                }
                CachedAssistantSegment::GenerativeUi(node) => {
                    let quote_summary = crate::generative_ui::summarize_ui_node_for_quote(node.as_ref());
                    let msg_origin = format!("{message_id}:ui:{idx}");
                    elements.push(
                        div()
                            .my_2()
                            .v_flex()
                            .gap(px(4.))
                            .when_some(quote_summary, |wrap, (q_kind, q_label, q_body)| {
                                wrap.child(
                                    div()
                                        .w_full()
                                        .h_flex()
                                        .justify_end()
                                        .child(
                                            Button::new(format!("genui-quote-{message_id}-{idx}"))
                                                .ghost()
                                                .xsmall()
                                                .tooltip(self.tr(
                                                    "引用该组件当前内容到对话输入框（不自动发送）",
                                                    "Quote widget content to composer without auto-sending",
                                                ))
                                                .child(self.tr("引用到对话", "Quote"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.attach_quote_chip(
                                                        q_kind,
                                                        q_label.clone(),
                                                        msg_origin.clone(),
                                                        None,
                                                        q_body.clone(),
                                                        Some(window),
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                            })
                            .child(crate::generative_ui::render_ui_node_with_state(
                                node.as_ref(),
                                Some((&self.session.id, &self.aux_ui.widget_states)),
                                c,
                                font_size,
                                is_dark,
                                |action, app: &mut PiDesktopApp, window, cx| {
                                    app.handle_generative_ui_action(action, window, cx);
                                },
                                cx,
                            ))
                            .into_any_element(),
                    );
                }
            }
        }

        (elements, cached_content.has_table)
    }

    pub(super) fn execute_command_block(
        &self,
        tool_id: &str,
        command: &str,
        content_width: Pixels,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = execute_command_key(&self.session.id, tool_id);
        let open = self.transcript_ui.expanded_tools.contains(&key);
        let font_size = self.ui_text(14.);
        let mut font = window.text_style().font();
        font.family = cx.theme().mono_font_family.clone();
        font.weight = gpui::FontWeight::NORMAL;
        let sample: SharedString = command.to_owned().into();
        let run = gpui::TextRun {
            len: sample.len(),
            font: font.clone(),
            color: rgb(c.text_primary).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let ch_run = gpui::TextRun {
            len: 1,
            font,
            color: rgb(c.text_primary).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let ch_width = window
            .text_system()
            .shape_line("0".into(), font_size, &[ch_run], None)
            .width;
        let text_width =
            execute_command_text_width(reasoning_summary_row_width(content_width), ch_width);
        let measured = window
            .text_system()
            .shape_text(sample.clone(), font_size, &[run], Some(text_width), None)
            .ok()
            .map(|lines| {
                lines
                    .iter()
                    .map(|line| line.size(px(EXECUTE_COMMAND_LINE_PX)).height)
                    .sum::<Pixels>()
            })
            .unwrap_or(px(EXECUTE_COMMAND_LINE_PX));
        let overflows = execute_command_overflows(measured);
        let toggle_label = if open {
            self.tr("收起", "Collapse")
        } else {
            self.tr("展开命令", "Show full command")
        };
        let command_scroll = self
            .scroll_ui
            .tool_output_scroll
            .borrow_mut()
            .entry(format!("{key}:scroll"))
            .or_default()
            .clone();
        let wheel_scroll = command_scroll.clone();
        let keyboard_scroll = command_scroll.clone();
        let toggle_scroll = command_scroll.clone();
        let chevron = Icon::new(Glyph::ChevronDown).size(px(12.));
        let chevron = if open {
            chevron.rotate(gpui::radians(std::f32::consts::PI))
        } else {
            chevron
        };
        div()
            .min_w_0()
            .v_flex()
            .gap(px(4.))
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(font_size)
            .line_height(px(EXECUTE_COMMAND_LINE_PX))
            .child(
                div()
                    .id(format!("{key}:viewport"))
                    .min_w_0()
                    .mr(px(-12.))
                    .pr(px(12.))
                    .max_h(execute_command_limit(open))
                    .track_scroll(&command_scroll)
                    .when(open, |body| body.overflow_y_scroll().focusable())
                    .when(!open, |body| body.overflow_hidden())
                    .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                        let delta_y = event.delta.pixel_delta(window.line_height()).y / px(1.);
                        let offset = -wheel_scroll.offset().y / px(1.);
                        let maximum = wheel_scroll.max_offset().y / px(1.);
                        if crate::transcript_scroll::nested_wheel_captures(delta_y, offset, maximum)
                        {
                            cx.stop_propagation();
                        }
                    })
                    .on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                        let modifiers = event.keystroke.modifiers;
                        if !open || modifiers.control || modifiers.platform || modifiers.alt {
                            return;
                        }
                        let offset = keyboard_scroll.offset();
                        if let Some((top, _)) = crate::transcript_scroll::keyboard_target(
                            &event.keystroke.key,
                            modifiers.shift,
                            -offset.y / px(1.),
                            keyboard_scroll.max_offset().y / px(1.),
                            keyboard_scroll.bounds().size.height / px(1.),
                        ) {
                            keyboard_scroll.set_offset(point(offset.x, px(-top)));
                            cx.stop_propagation();
                            window.refresh();
                        }
                    })
                    .child(
                        div()
                            .h_flex()
                            .items_start()
                            .gap(px(8.))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(rgba(c.foreground_subtle))
                                    .child("$"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(c.text_primary))
                                    .child(gpui_kit::base::SelectableText::new(
                                        format!("{key}:text"),
                                        sample,
                                    )),
                            ),
                    ),
            )
            .when(overflows || open, |block| {
                block.child(
                    div().pl(ch_width + px(8.)).child(
                        Button::new(format!("execute-command-toggle-{tool_id}"))
                            .text()
                            .h_auto()
                            .px_0()
                            .font_family(cx.theme().font_family.clone())
                            .accessibility_label(toggle_label)
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(self.ui_text(12.))
                                    .font_weight(gpui::FontWeight::NORMAL)
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(toggle_label)
                                    .child(chevron),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                toggle_scroll.set_offset(point(px(0.), px(0.)));
                                this.toggle_tool_expansion(&key);
                                this.notify_transcript(cx);
                            })),
                    ),
                )
            })
    }
}

const MAX_ASSISTANT_SEGMENT_CACHE_ENTRIES: usize = 256;

pub(super) fn upsert_assistant_segment_cache<T>(
    cache: &mut HashMap<String, (usize, u64, std::sync::Arc<T>)>,
    message_id: &str,
    text_len: usize,
    content_hash: u64,
    value: std::sync::Arc<T>,
) {
    if !cache.contains_key(message_id) && cache.len() >= MAX_ASSISTANT_SEGMENT_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(message_id.to_string(), (text_len, content_hash, value));
}

#[cfg(test)]
mod tests {
    use super::upsert_assistant_segment_cache;
    use std::collections::HashMap;
    use std::sync::Arc;

    #[test]
    fn streaming_updates_overwrite_in_place_without_evicting_other_messages() {
        let mut cache: HashMap<String, (usize, u64, Arc<&'static str>)> = HashMap::new();
        for i in 0..255 {
            upsert_assistant_segment_cache(
                &mut cache,
                &format!("msg-old-{i}"),
                10,
                i as u64,
                Arc::new("old"),
            );
        }
        upsert_assistant_segment_cache(&mut cache, "msg-stream", 1, 1, Arc::new("s0"));
        assert_eq!(cache.len(), 256);

        // 300 incremental token updates to the same streaming message must overwrite in place.
        for step in 1..=300 {
            upsert_assistant_segment_cache(
                &mut cache,
                "msg-stream",
                step,
                step as u64,
                Arc::new("streaming"),
            );
        }
        assert_eq!(cache.len(), 256);
        assert!(cache.contains_key("msg-old-0"));
        assert_eq!(cache.get("msg-stream").map(|(l, _, _)| *l), Some(300));
    }
}
