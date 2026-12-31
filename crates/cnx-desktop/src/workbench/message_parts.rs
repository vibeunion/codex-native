use super::*;

fn detect_inspectable_tool_payload(
    tool_name: &str,
    output: &str,
    is_error: bool,
) -> Option<(&'static str, &'static str, &'static str)> {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return None;
    }
    match tool_name {
        "doc_inspect_pages" => return Some(("doc_inspect", "文档检视 ↗", "Inspect Doc ↗")),
        "kb_search" | "kb_read_section" | "kb_query" | "kb_verify_case" => {
            return Some(("markdown", "知识库检视 ↗", "Inspect KB ↗"));
        }
        "delegate_agents" => return Some(("markdown", "子代理产出 ↗", "Inspect Run ↗")),
        name if name.starts_with("mcp__")
            || name == "mcp_read_resource"
            || name == "mcp_search_tools" =>
        {
            return Some(("mcp_resource", "侧栏检视 ↗", "Inspect MCP ↗"));
        }
        _ => {}
    }
    if is_error {
        return None;
    }
    let line_count = trimmed.lines().count();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && (line_count >= 6 || trimmed.len() >= 320)
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        return Some(("json", "JSON 检视 ↗", "Inspect JSON ↗"));
    }
    if line_count >= 12 || trimmed.len() >= 640 {
        if trimmed.contains("\n## ") || trimmed.starts_with("# ") || trimmed.contains("```") {
            return Some(("markdown", "在侧栏检视 ↗", "Inspect ↗"));
        }
        return Some(("text", "在侧栏检视 ↗", "Inspect ↗"));
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InlinePromptMentionChip {
    pub kind: &'static str, // "command" | "file" | "skill"
    pub label: String,
}

pub(crate) fn extract_inline_prompt_mentions(body: &str) -> Vec<InlinePromptMentionChip> {
    let mut chips = Vec::new();
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return chips;
    }
    for (idx, raw_tok) in trimmed.split_whitespace().enumerate() {
        let tok = raw_tok.trim_matches(|ch: char| matches!(ch, ',' | ';' | ')' | '(' | '"' | '\''));
        if idx == 0 && tok.starts_with('/') && tok.len() > 1 && !tok[1..].contains('/') {
            chips.push(InlinePromptMentionChip {
                kind: "command",
                label: tok.to_string(),
            });
        } else if let Some(rest) = tok.strip_prefix('@') {
            if !rest.is_empty()
                && !rest.contains('@')
                && (rest.contains('/') || rest.contains('.'))
                && !chips.iter().any(|c| c.kind == "file" && c.label == rest)
            {
                chips.push(InlinePromptMentionChip {
                    kind: "file",
                    label: rest.to_string(),
                });
            }
        } else if let Some(rest) = tok.strip_prefix('$') {
            if !rest.is_empty()
                && rest
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':'))
                && !chips.iter().any(|c| c.kind == "skill" && c.label == rest)
            {
                chips.push(InlinePromptMentionChip {
                    kind: "skill",
                    label: rest.to_string(),
                });
            }
        }
        if chips.len() >= 8 {
            break;
        }
    }
    chips
}

impl PiDesktopApp {
    pub(super) fn render_user_message(
        &self,
        message: &Message,
        view: Div,
        content_width: Pixels,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (raw_body, epilogue) = split_user_input_epilogue(&message.content, None);
        let (prefix_steer, body) = transcript_ux::split_steer_user_prefix(raw_body);
        let (display_body, inline_attachments) = presentation::split_user_inline_attachments(body);
        let is_steer = prefix_steer
            || matches!(
                message.effective_semantic_kind(),
                cnx_runtime::MessageSemanticKind::SteerInstruction
            );
        let attached_skills = message.skills.as_deref().unwrap_or(&[]);
        let attached_files = message.files.as_deref().unwrap_or(&[]);
        let attached_images = message.images.as_deref().unwrap_or(&[]);
        if display_body.trim().is_empty()
            && inline_attachments.is_empty()
            && !is_steer
            && epilogue.is_none()
            && attached_skills.is_empty()
            && attached_files.is_empty()
            && attached_images.is_empty()
        {
            return div().into_any_element();
        }
        let bubble_width = user_message_bubble_width(content_width);
        let bubble_surface = rgb(c.root_bg).blend(rgba(c.card_user_bg));
        let message_id = message.id.clone();
        let copy_text = if is_steer && epilogue.is_none() {
            body.to_string()
        } else {
            message.content.clone()
        };

        let mut bubble_card = user_message_bubble_frame(bubble_width, c);
        if is_steer {
            bubble_card = bubble_card.child(
                div()
                    .self_start()
                    .h_flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(7.))
                    .py(px(1.5))
                    .rounded(px(6.))
                    .bg(rgba(c.interaction_confirmation_surface))
                    .border_1()
                    .border_color(rgba(c.interaction_ask_fill))
                    .child(
                        Icon::new(Glyph::ArrowUp)
                            .size(px(11.))
                            .flex_shrink_0()
                            .text_color(rgb(c.interaction_confirmation_fg)),
                    )
                    .child(
                        div()
                            .text_size(self.ui_text(11.))
                            .font_semibold()
                            .text_color(rgb(c.interaction_confirmation_fg))
                            .child(self.tr("调整指令", "Steer")),
                    ),
            );
        }

        let inline_mentions = extract_inline_prompt_mentions(&display_body);
        if !attached_skills.is_empty() || !attached_files.is_empty() || !inline_mentions.is_empty()
        {
            let inspect_hint = self.tr("点击查看说明", "Click to view instructions");
            let file_hint = self.tr("点击查看文件变更", "Click to open in review");
            let skill_pills = attached_skills.iter().map(|skill_id| {
                let display_name = self.skill_display_name(skill_id);
                let skill_opt = self.skill_registry.get(skill_id).cloned();
                let tooltip = format!("{display_name} · {inspect_hint}");
                Button::new(format!("msg-skill-{}-{skill_id}", message.id))
                    .ghost()
                    .small()
                    .h(px(22.))
                    .px(px(7.))
                    .rounded(px(6.))
                    .bg(rgba(c.skill_node_bg))
                    .tooltip(tooltip)
                    .accessibility_label(display_name.clone())
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .min_w_0()
                            .max_w(px(220.))
                            .child(
                                Icon::new(Glyph::WandSparkles)
                                    .size(px(12.))
                                    .flex_shrink_0()
                                    .text_color(rgb(c.skill_node_fg)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(self.ui_text(12.))
                                    .font_medium()
                                    .text_color(rgb(c.skill_node_fg))
                                    .child(display_name),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(skill) = skill_opt.as_ref() {
                            this.open_skill_detail(skill, window, cx);
                        }
                    }))
            });
            let is_dark_files = Theme::global(cx).is_dark();
            let file_pills = attached_files.iter().enumerate().map(|(idx, rel_path)| {
                let short_name = rel_path.rsplit('/').next().unwrap_or(rel_path).to_string();
                let path_for_click = rel_path.clone();
                let tooltip = format!("{rel_path} · {file_hint}");
                Button::new(format!("msg-file-{}-{idx}", message.id))
                    .ghost()
                    .small()
                    .h(px(22.))
                    .px(px(7.))
                    .rounded(px(6.))
                    .bg(rgba(c.file_node_bg))
                    .tooltip(tooltip)
                    .accessibility_label(rel_path.clone())
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(5.))
                            .min_w_0()
                            .max_w(px(220.))
                            .child(crate::brand_icons::file_type_icon(
                                rel_path,
                                13.,
                                is_dark_files,
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(self.ui_text(12.))
                                    .font_medium()
                                    .text_color(rgb(c.file_node_fg))
                                    .child(short_name),
                            ),
                    )
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                        if ev.modifiers().shift {
                            this.open_review_file(path_for_click.clone(), window, cx);
                        } else {
                            this.open_file_preview(path_for_click.clone(), cx);
                        }
                    }))
            });
            bubble_card = bubble_card.child(
                div()
                    .id(format!("user-skills-{}", message.id))
                    .w_full()
                    .min_w_0()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(skill_pills)
                    .children(file_pills)
                    .children(
                        inline_mentions
                            .into_iter()
                            .filter(|m| match m.kind {
                                "file" => !attached_files.iter().any(|f| f == &m.label),
                                "skill" => !attached_skills.iter().any(|s| s == &m.label),
                                _ => true,
                            })
                            .enumerate()
                            .map(|(midx, chip)| {
                                let (chip_bg, chip_fg, prefix) = match chip.kind {
                                    "command" => {
                                        (rgba(c.command_node_bg), rgb(c.command_node_fg), "")
                                    }
                                    "skill" => (rgba(c.skill_node_bg), rgb(c.skill_node_fg), "$"),
                                    _ => (rgba(c.file_node_bg), rgb(c.file_node_fg), "@"),
                                };
                                let label_copy = chip.label.clone();
                                let is_file_chip = chip.kind == "file";
                                div()
                                    .id(format!("msg-inline-chip-{}-{midx}", message.id))
                                    .h(px(22.))
                                    .px(px(7.))
                                    .rounded(px(6.))
                                    .bg(chip_bg)
                                    .h_flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when(is_file_chip, |el| {
                                        el.cursor_pointer().on_click(cx.listener(
                                            move |this, _, _, cx| {
                                                this.open_file_preview(label_copy.clone(), cx);
                                            },
                                        ))
                                    })
                                    .child(
                                        div()
                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                            .text_size(self.ui_text(11.5))
                                            .font_medium()
                                            .text_color(chip_fg)
                                            .child(format!("{prefix}{}", chip.label)),
                                    )
                            }),
                    ),
            );
        }

        if !attached_images.is_empty() {
            let thumbs: Vec<_> = attached_images
                .iter()
                .enumerate()
                .filter_map(|(idx, img_att)| {
                    let key = format!("msg-img-{}-{idx}", message.id);
                    let img_res = self.cached_tool_image(&key, img_att)?;
                    let preview_att = img_att.clone();
                    let preview_prefix = format!("sent-{}", message.id);
                    Some(
                        div()
                            .id(format!("user-msg-img-{}-{idx}", message.id))
                            .cursor_pointer()
                            .rounded(px(8.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.card_bg))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                // Write into the shared `cnx-image-previews` temp dir so
                                // `review::load_preview_image_bytes` accepts the absolute
                                // preview path; plain temp-dir files are rejected.
                                let path = Self::write_image_attachment_preview(
                                    &preview_prefix,
                                    idx,
                                    &preview_att,
                                );
                                if let Some(path) = path {
                                    this.open_file_preview(path, cx);
                                } else {
                                    this.push_toast(
                                        crate::toast_stack::ToastKind::Error,
                                        this.tr("图片预览失败", "Image preview failed").to_string(),
                                        Some(
                                            this.tr(
                                                "无法解码对话中的图片附件",
                                                "Could not decode the chat image attachment",
                                            )
                                            .to_string(),
                                        ),
                                        cx,
                                    );
                                }
                            }))
                            .child(
                                gpui::img(gpui::ImageSource::Image(img_res))
                                    .max_w(px(180.))
                                    .max_h(px(120.))
                                    .object_fit(gpui::ObjectFit::Contain),
                            )
                            .into_any_element(),
                    )
                })
                .collect();
            if !thumbs.is_empty() {
                bubble_card = bubble_card.child(
                    div()
                        .w_full()
                        .h_flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(thumbs),
                );
            }
        }

        if !inline_attachments.is_empty() {
            let is_zh = self.language == Language::Chinese;
            let att_msg_id = message.id.clone();
            bubble_card = bubble_card.child(
                div()
                    .id(format!("user-inline-attachments-{}", message.id))
                    .w_full()
                    .min_w_0()
                    .v_flex()
                    .gap(px(4.))
                    .children(inline_attachments.into_iter().enumerate().map(
                        |(att_idx, att)| {
                            let att_key = format!(
                                "user-inline-att:{}:{att_idx}",
                                message.id
                            );
                            let att_open = self.transcript_ui.expanded_tools.contains(&att_key);
                            let att_key_toggle = att_key.clone();
                            let att_msg = att_msg_id.clone();
                            let meta = if att.meta.is_empty() {
                                att.kind.clone()
                            } else {
                                format!("{} · {}", att.kind, att.meta)
                            };
                            let sensitive = {
                                let lower = att.content.to_ascii_lowercase();
                                ["token", "secret", "password", "api_key", "bearer"]
                                    .iter()
                                    .any(|needle| lower.contains(needle))
                            };
                            div()
                                .w_full()
                                .min_w_0()
                                .v_flex()
                                .gap(px(4.))
                                .child(
                                    Button::new(format!(
                                        "user-inline-att-toggle-{}-{att_idx}",
                                        message.id
                                    ))
                                    .ghost()
                                    .small()
                                    .h(px(24.))
                                    .px(px(7.))
                                    .rounded(px(6.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .min_w_0()
                                            .child(Icon::new(Glyph::File).size(px(12.)))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.))
                                                    .font_medium()
                                                    .child(format!("{} · {}", att.title, meta)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(self.ui_text(11.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(if att_open {
                                                        self.tr("收起", "Collapse")
                                                    } else {
                                                        self.tr("展开", "Expand")
                                                    }),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.transcript_ui.expanded_tools.remove(&att_key_toggle) {
                                            this.transcript_ui
                                                .expanded_tools
                                                .insert(att_key_toggle.clone());
                                        }
                                        this.notify_transcript(cx);
                                    })),
                                )
                                .when(att_open, |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .px(px(8.))
                                            .py(px(6.))
                                            .rounded(px(7.))
                                            .border_1()
                                            .border_color(rgba(c.card_border))
                                            .bg(rgb(c.card_bg))
                                            .v_flex()
                                            .gap(px(4.))
                                            .when(sensitive, |box_col| {
                                                box_col.child(
                                                    div()
                                                        .text_size(self.ui_text(10.5))
                                                        .text_color(rgb(c.workflow_error))
                                                        .child(if is_zh {
                                                            "注意：附件内容可能包含凭据/令牌，请勿分享或提交到公开位置。"
                                                        } else {
                                                            "Note: this attachment may contain credentials/tokens; do not share it publicly."
                                                        }),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .font_family(
                                                        cx.theme().mono_font_family.clone(),
                                                    )
                                                    .text_size(self.ui_text(11.))
                                                    .child(gpui_kit::base::SelectableText::new(
                                                        format!("user-inline-att-content-{att_msg}-{att_idx}"),
                                                        att.content,
                                                    )),
                                            ),
                                    )
                                })
                        },
                    )),
            );
        }

        if !display_body.trim().is_empty() {
            let text: SharedString = display_body.to_string().into();
            let ui_font_size = self.ui_text(14.);
            let max_text_width = user_message_text_width(bubble_width);
            let cache_key = (
                message.id.clone(),
                display_body.len(),
                (f32::from(max_text_width) * 10.0).round() as i32,
                (f32::from(ui_font_size) * 10.0).round() as i32,
            );
            let cached_height = self
                .caches
                .user_msg_height_cache
                .borrow()
                .get(&cache_key)
                .copied();
            let text_height = match cached_height {
                Some(height) => height,
                None => {
                    let run = gpui::TextRun {
                        len: text.len(),
                        font: window.text_style().font(),
                        color: rgb(c.text_primary).into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let measured = window
                        .text_system()
                        .shape_text(
                            text.clone(),
                            ui_font_size,
                            &[run],
                            Some(max_text_width),
                            None,
                        )
                        .ok()
                        .map(|lines| {
                            lines
                                .iter()
                                .map(|line| {
                                    line.size(user_message_line_height(ui_font_size)).height
                                })
                                .sum::<Pixels>()
                        });
                    let mut cache = self.caches.user_msg_height_cache.borrow_mut();
                    if cache.len() >= 512 {
                        cache.clear();
                    }
                    cache.insert(cache_key, measured);
                    measured
                }
            };
            let expand_key =
                user_message_disclosure_key(&self.session.id, &message.id, &display_body);
            let expanded = self.transcript_ui.expanded_tools.contains(&expand_key);
            let expandable = user_message_disclosure_is_visible(expanded, text_height);
            let max_height = user_message_height_motion(
                expand_key.clone().into(),
                expanded,
                text_height,
                self.preferences.reduced_motion,
                window,
                cx,
            );
            let toggle_label = if expanded {
                self.tr("收起消息", "Collapse message")
            } else {
                self.tr("展开消息", "Expand message")
            };

            let body_element = div()
                .relative()
                .min_w_0()
                .v_flex()
                .child(
                    user_message_content_frame(self.ui_text(14.), max_height).child(
                        gpui_kit::base::SelectableText::new(format!("user-{}", message.id), text),
                    ),
                )
                .when(expandable, |body| {
                    body.child(
                        div()
                            .w_full()
                            .h_flex()
                            .justify_center()
                            .when(!expanded, |toggle| {
                                toggle.absolute().bottom_0().left_0().child(
                                    div()
                                        .absolute()
                                        .bottom_0()
                                        .left_0()
                                        .right_0()
                                        .h(user_message_fade_height(text_height, max_height))
                                        .bg(gpui::linear_gradient(
                                            180.,
                                            gpui::linear_color_stop(bubble_surface.alpha(0.), 0.),
                                            gpui::linear_color_stop(bubble_surface, 1.),
                                        )),
                                )
                            })
                            .when(expanded, |toggle| toggle.pt(px(8.)))
                            .child(UserMessageDisclosure {
                                id: expand_key.clone().into(),
                                expanded,
                                colors: *c,
                                reduced_motion: self.preferences.reduced_motion,
                                button: user_message_disclosure_button(
                                    expand_key.clone(),
                                    expanded,
                                )
                                .tooltip(toggle_label)
                                .accessibility_label(toggle_label)
                                .child(
                                    Icon::new(if expanded {
                                        Glyph::ChevronUp
                                    } else {
                                        Glyph::ChevronDown
                                    })
                                    .size(px(16.)),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.toggle_tool_expansion(&expand_key);
                                        this.notify_transcript(cx);
                                    },
                                )),
                            }),
                    )
                });

            bubble_card = bubble_card.child(body_element);
        }

        if let Some(epilogue_text) = epilogue {
            let epilogue_key = format!("user-epilogue-{}-{}", self.session.id, message.id);
            let epilogue_open = self.transcript_ui.expanded_tools.contains(&epilogue_key);
            let epilogue_label = self.tr("工作流引擎指令", "Workflow engine instructions");
            let epilogue_trimmed = trim_epilogue_lead(epilogue_text);

            let epilogue_element = div()
                .id(format!("epilogue-{}", message.id))
                .v_flex()
                .items_start()
                .gap(px(4.))
                .min_w_0()
                .w_full()
                .child(
                    user_epilogue_toggle(
                        format!("epilogue-toggle-{}", message.id),
                        epilogue_label,
                        epilogue_open,
                        self.ui_text(10.),
                        c,
                    )
                    .on_click(cx.listener({
                        let key = epilogue_key.clone();
                        move |this, _, _, cx| {
                            this.toggle_tool_expansion(&key);
                            this.notify_transcript(cx);
                        }
                    })),
                )
                .when(epilogue_open, |f| {
                    f.child(
                        div()
                            .id(format!("epilogue-body-{}", message.id))
                            .w_full()
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(self.ui_text(12.))
                            .line_height(relative(1.5))
                            .text_color(rgba(c.foreground_subtle))
                            .child(gpui_kit::base::SelectableText::new(
                                format!("epilogue-text-{}", message.id),
                                epilogue_trimmed.to_string(),
                            )),
                    )
                });

            bubble_card = bubble_card.child(epilogue_element);
        }

        let undelivered_tail_user = !self.is_executing
            && !self.run_stopped
            && self.run_error.is_some()
            && self
                .session
                .messages
                .iter()
                .rfind(|m| m.role != cnx_runtime::Role::System)
                .is_some_and(|last| last.id == message.id);

        self.track_message_hover(message_id.clone(), view.items_end(), cx)
            .child(
                div()
                    .min_w_0()
                    .max_w(bubble_width)
                    .v_flex()
                    .items_end()
                    .child(bubble_card)
                    .when(undelivered_tail_user, |column| {
                        column.child(
                            div()
                                .mt(px(4.))
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(rgba(c.card_user_bg))
                                .text_size(self.ui_text(11.5))
                                .text_color(rgb(c.workflow_error))
                                .child(self.tr(
                                    "未送达模型 · 点击下方「重试」重新发送",
                                    "Not delivered · click Retry below",
                                )),
                        )
                    })
                    .when(!copy_text.is_empty(), |column| {
                        column.child(self.message_actions(
                            &message_id,
                            copy_text.into(),
                            message.pinned,
                            false,
                            None,
                            c,
                            window,
                            cx,
                        ))
                    }),
            )
            .into_any_element()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "GPUI tool result row keeps explicit render index, container, width, theme, and context inputs"
    )]
    pub(super) fn render_tool_result_message(
        &self,
        message: &Message,
        tool: &cnx_runtime::ToolResult,
        render_index: &CachedTranscriptRenderIndex,
        view: Div,
        content_width: Pixels,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_cleared_history_output =
            tool.output.trim() == cnx_runtime::compact::CLEARED_TOOL_RESULT_MARKER;
        let effective_error = !is_cleared_history_output
            && (tool.is_error || transcript_ux::looks_like_unflagged_tool_error(&tool.output));
        if self.aux_ui.tool_errors_only_filter && !effective_error {
            return div().into_any_element();
        }
        let id = tool.tool_call_id.clone();
        let expanded = self.transcript_ui.expanded_tools.contains(&id);
        let arguments = render_index.tool_call_args.get(id.as_str());
        let command_text = argument_text(arguments, "command")
            .filter(|_| matches!(tool.name.as_str(), "bash" | "execute" | "shell"))
            .map(str::to_owned);
        let auto_recovered =
            effective_error && render_index.auto_recovered_tool_ids.contains(id.as_str());
        let mut copy = tool_summary_copy(
            &tool.name,
            arguments,
            if effective_error && !auto_recovered {
                ToolSummaryPhase::Failed
            } else {
                ToolSummaryPhase::Done
            },
        );
        // An open terminal row or structured error card moves the command into the panel.
        if terminal_summary_hides_detail(&tool.name, expanded, command_text.is_some()) {
            copy.detail.clear();
        }
        let (mut summary, mut label) =
            self.present_summary(copy, Some(expanded), KindEmphasis::Quiet);
        if auto_recovered {
            let rec_tag = self.tr("已自动恢复", "Auto-recovered");
            summary.status = rec_tag.to_string().into();
            label = format!("{label} · {rec_tag}");
        }
        summary.id_key = id.clone().into();
        summary.is_dark = Theme::global(cx).is_dark();
        let ws_dir = self.active_workspace_dir();
        let formatted_file_path = tool_file_path_for_display(&tool.name, arguments)
            .map(|raw| transcript_ux::format_tool_path_for_display(&raw, &ws_dir));
        summary.file_path = formatted_file_path
            .as_ref()
            .map(|fp| fp.inline_display.clone());
        let inline_diff_preview = (!tool.is_error)
            .then(|| {
                inline_diff_cards::extract_inline_edit_diff_preview(
                    &tool.name,
                    arguments,
                    Some(tool.output.as_str()),
                )
            })
            .flatten();
        let ask_question_rows =
            if matches!(tool.name.as_str(), "ask_user_question" | "ask_question") {
                specialized_tool_cards::extract_ask_question_rows(
                    arguments,
                    &tool.output,
                    tool.is_error,
                    self.language == Language::Chinese,
                )
            } else {
                Vec::new()
            };
        let todo_preview_items = if tool.name == "todo" && !tool.is_error {
            specialized_tool_cards::extract_todo_items_from_call(
                arguments,
                Some(tool.output.as_str()),
            )
        } else {
            Vec::new()
        };
        let delegate_preview = if tool.name == "delegate_agents" {
            specialized_tool_cards::extract_delegate_agents_preview(
                arguments,
                &tool.output,
                tool.is_error,
                false,
                self.language == Language::Chinese,
            )
        } else {
            None
        };
        summary.diff_counts = inline_diff_preview
            .as_ref()
            .filter(|p| p.additions > 0 || p.deletions > 0)
            .map(|p| (p.additions, p.deletions));
        let group_name: SharedString = format!("tool-hover-{id}").into();
        let (_opacity, radians) = disclosure_motion(
            DisclosureMotionOptions {
                id: format!("tool-chevron-{id}").into(),
                revealed: expanded,
                expanded,
                reduced_motion: self.preferences.reduced_motion,
                duration_ms: 200,
                ease: [0.0, 0.0, 0.2, 1.0],
            },
            window,
            cx,
        );
        summary.chevron_opacity = if expanded { 1. } else { 0. };
        summary.chevron_radians = radians;
        summary.chevron_group = Some(group_name.clone());
        let tooltip = if let Some(ref fp) = formatted_file_path {
            fp.copy_path.clone()
        } else if tool.is_error && !tool.output.trim().is_empty() {
            clip_tooltip(tool.output.trim())
        } else {
            label.clone()
        };
        let inspectable = detect_inspectable_tool_payload(&tool.name, &tool.output, tool.is_error);
        view.gap(px(0.))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .max_w_full()
                    .self_start()
                    .child(
                        div()
                            .id(group_name.clone())
                            .group(group_name)
                            .min_w_0()
                            .max_w_full()
                            .child(
                                Button::new(format!("tool-{id}"))
                                    .text()
                                    .h_auto()
                                    .p_0()
                                    .w_auto()
                                    .max_w_full()
                                    .self_start()
                                    .justify_start()
                                    .toggled(expanded)
                                    .accessibility_label(label.clone())
                                    .tooltip(tooltip)
                                    .child(tool_summary_content(&summary, c))
                                    .on_click({
                                        let toggle_id = id.clone();
                                        cx.listener(move |this, _, _, cx| {
                                            if this
                                                .transcript_ui
                                                .expanded_tools
                                                .contains(&toggle_id)
                                            {
                                                let command_key = execute_command_key(
                                                    &this.session.id,
                                                    &toggle_id,
                                                );
                                                this.transcript_ui
                                                    .expanded_tools
                                                    .remove(&command_key);
                                                this.scroll_ui
                                                    .tool_output_scroll
                                                    .borrow_mut()
                                                    .remove(&format!("{command_key}:scroll"));
                                            }
                                            this.toggle_tool_expansion(&toggle_id);
                                            this.notify_transcript(cx);
                                        })
                                    }),
                            ),
                    )
                    .when_some(
                        (!tool.is_error
                            && crate::inline_annotations::is_readonly_exploration_tool(&tool.name))
                        .then(|| self.compute_readonly_probe_milestone(&message.id)),
                        |row, maybe_milestone| {
                            let Some((probe_count, file_count)) = maybe_milestone else {
                                return row;
                            };
                            let lbl = crate::inline_annotations::format_readonly_milestone_label(
                                probe_count,
                                file_count,
                                self.language == Language::Chinese,
                            );
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(rgba(c.card_user_bg))
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .text_size(px(10.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(lbl),
                            )
                        },
                    )
                    .when_some(inspectable, |row, (ins_kind, zh_lbl, en_lbl)| {
                        let ins_id = id.clone();
                        let ins_title = label.clone();
                        let ins_kind_str = ins_kind.to_string();
                        let ins_content = tool.output.clone();
                        row.child(
                            Button::new(format!("tool-side-inspect-{id}"))
                                .ghost()
                                .xsmall()
                                .flex_shrink_0()
                                .tooltip(self.tr(
                                    "在右侧原生检视面板打开结构化视图",
                                    "Open structured view in the right Inspector pane",
                                ))
                                .child(self.tr(zh_lbl, en_lbl))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_side_inspector_artifact(
                                        ins_id.clone(),
                                        ins_title.clone(),
                                        ins_kind_str.clone(),
                                        ins_content.clone(),
                                        cx,
                                    );
                                })),
                        )
                    })
                    .when_some(formatted_file_path, |row, fp| {
                        let copy_path_val = fp.copy_path;
                        row.child(
                            Button::new(format!("tool-copy-path-{id}"))
                                .ghost()
                                .xsmall()
                                .flex_shrink_0()
                                .tooltip(copy_path_val.clone())
                                .child(self.tr("复制路径", "Copy path"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        copy_path_val.clone(),
                                    ));
                                    this.status_message =
                                        this.tr("已复制文件路径", "Copied file path").into();
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(
                matches!(tool.name.as_str(), "desktop" | "browser") && !tool.images.is_empty(),
                |view| {
                    let mut cards = view;
                    for (idx, attachment) in tool.images.iter().enumerate() {
                        let cache_key = format!("{}:{idx}", message.id);
                        let Some(img_handle) = self.cached_tool_image(&cache_key, attachment)
                        else {
                            continue;
                        };
                        let dims = match (attachment.width, attachment.height) {
                            (Some(w), Some(h)) => format!("{w}×{h}"),
                            _ => attachment.mime_type.clone(),
                        };
                        let action_label =
                            argument_text(arguments, "action").unwrap_or("screenshot");
                        let preview_attachment = attachment.clone();
                        let preview_prefix = format!("tool-{}-{}", message.id, tool.name);
                        cards = cards.child(
                            div()
                                .id(format!("tool-img-card-{}-{idx}", message.id))
                                .mt(px(6.))
                                .mb(px(4.))
                                .p(px(10.))
                                .rounded(px(10.))
                                .border_1()
                                .border_color(rgba(c.settings_border))
                                .bg(rgb(c.panel_bg))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(path) = Self::write_image_attachment_preview(
                                        &preview_prefix,
                                        idx,
                                        &preview_attachment,
                                    ) {
                                        this.open_file_preview(path, cx);
                                    }
                                }))
                                .v_flex()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .text_size(self.ui_text(12.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(format!("{} · {}", tool.name, action_label))
                                        .child(dims),
                                )
                                .child(
                                    gpui_kit::img(img_handle)
                                        .max_h(px(220.))
                                        .max_w_full()
                                        .object_fit(gpui_kit::ObjectFit::Contain)
                                        .rounded(px(6.)),
                                ),
                        );
                    }
                    cards
                },
            )
            .when_some(
                {
                    #[cfg(feature = "nsh-ui")]
                    {
                        if tool.name == "render_nsh_ui" && !tool.is_error {
                            cnx_runtime::tools::nsh_ui::parse_nsh_ui_tool_output(&tool.output)
                        } else {
                            None
                        }
                    }
                    #[cfg(not(feature = "nsh-ui"))]
                    {
                        Option::<()>::None
                    }
                },
                |view, ui| {
                    #[cfg(feature = "nsh-ui")]
                    {
                        view.child(self.render_nsh_ui_tool_card(&message.id, &ui, c, window, cx))
                    }
                    #[cfg(not(feature = "nsh-ui"))]
                    {
                        _ = &ui;
                        view
                    }
                },
            )
            .when(!ask_question_rows.is_empty(), |view| {
                view.child(self.render_ask_question_tool_card(&id, &ask_question_rows, c))
            })
            .when(expanded && effective_error && ask_question_rows.is_empty(), |view| {
                view.child(self.render_structured_tool_error_card(
                    &message.id,
                    &id,
                    &tool.name,
                    command_text.as_deref(),
                    &tool.output,
                    content_width,
                    c,
                    window,
                    cx,
                ))
            })
            .when(expanded && !effective_error, |view| {
                if !ask_question_rows.is_empty() {
                    return view;
                }
                if let Some(ref diff_preview) = inline_diff_preview {
                    return view.child(self.render_inline_edit_diff_card(&id, diff_preview, c, cx));
                }
                if !todo_preview_items.is_empty() {
                    return view.child(self.render_todo_tool_card(&id, &todo_preview_items, c));
                }
                if let Some((ref d_title, ref d_mode, ref d_agents)) = delegate_preview {
                    return view.child(self.render_delegate_agents_tool_card(
                        &id,
                        d_title,
                        d_mode,
                        d_agents,
                        &tool.output,
                        c,
                        cx,
                    ));
                }
                let (_, output_max_height) = raw_tool_output_presentation(&tool.name);
                let output_font_size = raw_tool_output_font_size(
                    &tool.name,
                    f32::from(self.preferences.ui_font_size_px),
                );
                let chrome = tool_output_chrome(&tool.name);
                let scroll_id = format!("tool-output-scroll-{}", message.id);
                let scroll = self
                    .scroll_ui
                    .tool_output_scroll
                    .borrow_mut()
                    .entry(scroll_id.clone())
                    .or_default()
                    .clone();
                let wheel_scroll = scroll.clone();
                let output = tool.output.clone();
                let empty_output = chrome.bordered && output.trim().is_empty();
                let no_output = self.tr("没有输出。", "No output.").to_string();
                view.child(
                    div()
                        .min_w_0()
                        .mt(chrome.before)
                        .mb(chrome.after)
                        .px(chrome.pad_x)
                        .py(chrome.pad_y)
                        .rounded(chrome.radius)
                        .v_flex()
                        .gap(px(12.))
                        .bg(if chrome.bordered {
                            rgb(c.panel_bg)
                        } else {
                            rgba(c.card_user_bg)
                        })
                        .when(chrome.bordered, |panel| {
                            panel.border_1().border_color(rgba(c.settings_border))
                        })
                        .when(command_text.is_some(), |panel| {
                            panel.child(self.execute_command_block(
                                &id,
                                command_text.as_deref().unwrap_or_default(),
                                content_width,
                                c,
                                window,
                                cx,
                            ))
                        })
                        .child(if is_cleared_history_output {
                            let time_str = message_time_label(
                                message.timestamp,
                                self.language == Language::Chinese,
                            )
                            .unwrap_or_default();
                            let cleared_note = if self.language == Language::Chinese {
                                if time_str.is_empty() {
                                    format!(
                                        "历史工具输出已自动归档清理以节省上下文空间（工具：{} · 状态：已完成）",
                                        tool.name
                                    )
                                } else {
                                    format!(
                                        "历史工具输出已自动归档清理以节省上下文空间（工具：{} · 时间：{} · 状态：已完成）",
                                        tool.name, time_str
                                    )
                                }
                            } else if time_str.is_empty() {
                                format!(
                                    "Historical tool output was archived to save context space (tool: {} · status: completed)",
                                    tool.name
                                )
                            } else {
                                format!(
                                    "Historical tool output was archived to save context space (tool: {} · time: {} · status: completed)",
                                    tool.name, time_str
                                )
                            };
                            div()
                                .text_size(self.ui_text(12.))
                                .line_height(px(18.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(cleared_note)
                                .into_any_element()
                        } else if empty_output {
                            div()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(output_font_size)
                                .line_height(px(20.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(no_output)
                                .into_any_element()
                        } else {
                            div()
                                .id(scroll_id)
                                .min_w_0()
                                .max_h(output_max_height)
                                .overflow_y_scroll()
                                .track_scroll(&scroll)
                                .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                                    let delta_y =
                                        event.delta.pixel_delta(window.line_height()).y / px(1.);
                                    let offset = -wheel_scroll.offset().y / px(1.);
                                    let maximum = wheel_scroll.max_offset().y / px(1.);
                                    if crate::transcript_scroll::nested_wheel_captures(
                                        delta_y, offset, maximum,
                                    ) {
                                        cx.stop_propagation();
                                    }
                                })
                                .text_size(output_font_size)
                                .line_height(px(20.))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_color(rgba(c.foreground_subtle))
                                .child(gpui_kit::base::SelectableText::new(
                                    format!("tool-output-{}", message.id),
                                    output,
                                ))
                                .into_any_element()
                        }),
                )
            })
            .into_any_element()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "GPUI reasoning accordion keeps explicit message, stream tail, width, theme, and context inputs"
    )]
    pub(super) fn append_reasoning_section(
        &self,
        message: &Message,
        reasoning: &str,
        last_message_id: Option<&str>,
        mut view: Div,
        content_width: Pixels,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = format!("reasoning-{}", message.id);
        let expanded = self.transcript_ui.expanded_tools.contains(&id);
        let streaming_reasoning = reasoning_summary_is_streaming(
            self.is_executing,
            last_message_id == Some(message.id.as_str()),
            message.content.is_empty(),
            message
                .tool_calls
                .as_ref()
                .is_some_and(|calls| !calls.is_empty()),
        );
        let thought = if streaming_reasoning {
            self.tr("正在思考", "Thinking")
        } else {
            self.tr("思考", "Thought")
        };
        let live_elapsed_ms = if streaming_reasoning {
            self.arm_reasoning_roll_wake(
                std::time::Instant::now() + std::time::Duration::from_secs(1),
                cx,
            );
            self.active_runs
                .get(&self.session.id)
                .and_then(|r| r.reasoning_started_at.get(&message.id))
                .map(|t| t.elapsed().as_millis() as u64)
        } else {
            message.reasoning_duration_ms
        };
        let is_zh = self.language == Language::Chinese;
        let duration_opt =
            transcript_ux::format_optional_reasoning_duration(live_elapsed_ms, is_zh);
        let collapsed_digest = if !streaming_reasoning && !expanded {
            let ws_dir = self.active_workspace_dir();
            transcript_ux::present_collapsed_reasoning_digest(
                reasoning,
                message.tool_calls.as_deref(),
                &ws_dir,
                is_zh,
                48,
            )
        } else {
            None
        };
        let live_preview = if streaming_reasoning && !expanded {
            let preview = extract_live_reasoning_preview(reasoning, 3);
            (!preview.is_empty()).then_some(preview)
        } else {
            None
        };
        let muted = rgba(c.foreground_subtlest);
        let text_size = self.ui_text(14.);
        // Playback can still be showing the held line, so scroll that line rather than the latest one.
        let streaming_summary =
            if reasoning_streaming_summary_is_shown(streaming_reasoning, expanded) {
                reasoning_streaming_summary_line(reasoning).and_then(|line| {
                    let cleaned_line = clean_reasoning_line(line.text);
                    if cleaned_line.is_empty() {
                        return None;
                    }
                    let (generation, incoming, outgoing, wake) = remember_reasoning_summary(
                        &self.scroll_ui.reasoning_summary_rolls,
                        &message.id,
                        line.index,
                        &cleaned_line,
                        std::time::Instant::now(),
                        !self.preferences.reduced_motion,
                    );
                    if let Some(deadline) = wake {
                        self.arm_reasoning_roll_wake(deadline, cx);
                    }
                    let label_width =
                        shaped_text_width(window, thought, text_size, gpui::FontWeight::MEDIUM);
                    let dot_width =
                        shaped_text_width(window, "·", text_size, gpui::FontWeight::NORMAL);
                    let elapsed_width = if let Some(ref dur_txt) = duration_opt {
                        dot_width
                            + shaped_text_width(
                                window,
                                dur_txt,
                                text_size,
                                gpui::FontWeight::NORMAL,
                            )
                            + px(16.)
                    } else {
                        px(0.)
                    };
                    let budget = reasoning_summary_text_budget(
                        reasoning_summary_row_width(content_width),
                        label_width + elapsed_width,
                        dot_width,
                    );
                    visible_reasoning_summary(&incoming, outgoing.as_deref(), budget, |sample| {
                        shaped_text_width(window, sample, text_size, gpui::FontWeight::NORMAL)
                    })
                    .map(|window| (window, generation))
                })
            } else {
                self.scroll_ui
                    .reasoning_summary_rolls
                    .borrow_mut()
                    .remove(&message.id);
                None
            };
        let mut label_parts: Vec<String> = vec![thought.to_string()];
        if let Some(ref dur_txt) = duration_opt {
            label_parts.push(dur_txt.clone());
        }
        if let Some((summary, _)) = streaming_summary.as_ref() {
            if !summary.text.is_empty() {
                label_parts.push(summary.text.clone());
            }
        } else if let Some(ref digest) = collapsed_digest {
            label_parts.push(digest.summary.clone());
        }
        let reasoning_label = label_parts.join(" · ");
        let reasoning_group: SharedString = format!("reasoning-hover-{id}").into();
        let (_reasoning_opacity, reasoning_radians) = disclosure_motion(
            DisclosureMotionOptions {
                id: format!("reasoning-chevron-{}", message.id).into(),
                revealed: expanded,
                expanded,
                reduced_motion: self.preferences.reduced_motion,
                duration_ms: 150,
                ease: [0.4, 0.0, 0.2, 1.0],
            },
            window,
            cx,
        );
        let toggle_id = id.clone();
        let preview_toggle_id = id.clone();
        let copy_reasoning_text = reasoning.to_owned();
        let copy_reasoning_label = self.tr("复制", "Copy");
        let meta_label = match duration_opt.as_deref() {
            Some(dur_txt) => format!(
                "{} · {} · {} {}",
                self.tr("思考过程", "Reasoning"),
                dur_txt,
                reasoning.chars().count(),
                self.tr("字", "chars")
            ),
            None => format!(
                "{} · {} {}",
                self.tr("思考过程", "Reasoning"),
                reasoning.chars().count(),
                self.tr("字", "chars")
            ),
        };
        let r_ann_key = format!("{}:reasoning", message.id);
        let r_ann_num = self
            .draft_state
            .inline_annotations
            .get(&self.session.id)
            .and_then(|q| q.badge_number(&r_ann_key));
        let r_ann_lbl = match r_ann_num {
            Some(n) => format!(
                "{} {}",
                crate::inline_annotations::circled_annotation_badge(n),
                self.tr("批注", "Note")
            ),
            None => self.tr("+ 批注", "+ Note").to_string(),
        };
        let (r_ann_excerpt, r_ann_raw_en) = if self.language == Language::Chinese {
            if let Some(ref digest) = collapsed_digest {
                if digest.is_english_source && !digest.summary.trim().is_empty() {
                    (digest.summary.clone(), Some(copy_reasoning_text.clone()))
                } else {
                    (copy_reasoning_text.clone(), None)
                }
            } else {
                (copy_reasoning_text.clone(), None)
            }
        } else {
            (copy_reasoning_text.clone(), None)
        };
        let r_ann_title = self.tr("思考过程", "Reasoning").to_string();
        let r_ann_msg_id = message.id.clone();
        view = view
            .child(
                div()
                    .id(reasoning_group.clone())
                    .group(reasoning_group.clone())
                    .max_w_full()
                    .self_start()
                    .h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Button::new(id)
                            .text()
                            .h_auto()
                            .p_0()
                            .w_auto()
                            .max_w_full()
                            .self_start()
                            .justify_start()
                            .toggled(expanded)
                            .accessibility_label(reasoning_label.clone())
                            .tooltip(reasoning_label)
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .min_w_0()
                                    .max_w_full()
                                    .text_size(text_size)
                                    .child(
                                        Icon::new(Glyph::Brain)
                                            .size(px(16.))
                                            .flex_shrink_0()
                                            .text_color(if streaming_reasoning {
                                                gpui::Hsla::from(rgb(c.workflow_active))
                                            } else {
                                                gpui::Hsla::from(muted)
                                            }),
                                    )
                                    .child(if streaming_reasoning {
                                        if self.preferences.reduced_motion {
                                            medium_label(thought.into(), gradient_text_strong(c))
                                        } else {
                                            sweeping_medium_label(
                                                format!("reasoning-sweep-{}", message.id).into(),
                                                thought.into(),
                                                gradient_text_strong(c),
                                            )
                                        }
                                    } else {
                                        medium_label(thought.into(), muted)
                                    })
                                    .when_some(duration_opt.clone(), |row, dur_txt| {
                                        row.child(
                                            div().flex_shrink_0().text_color(muted).child("·"),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .whitespace_nowrap()
                                                .text_color(muted)
                                                .child(dur_txt),
                                        )
                                    })
                                    .when_some(collapsed_digest, |row, digest| {
                                        row.child(
                                            div().flex_shrink_0().text_color(muted).child("·"),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(digest.summary),
                                        )
                                        .when(
                                            digest.is_english_source,
                                            |r| {
                                                r.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(5.))
                                                        .py(px(0.5))
                                                        .rounded(px(4.))
                                                        .border_1()
                                                        .border_color(rgba(c.card_border))
                                                        .bg(rgba(c.card_user_bg))
                                                        .text_size(px(10.))
                                                        .text_color(muted)
                                                        .child("英文原文"),
                                                )
                                            },
                                        )
                                    })
                                    .when_some(streaming_summary, |row, (summary, generation)| {
                                        let surface = rgb(c.root_bg);
                                        let summary_color = rgba(c.foreground_subtle);
                                        row.child(
                                            div()
                                                .flex_shrink_0()
                                                .font_weight(gpui::FontWeight::NORMAL)
                                                .text_color(muted)
                                                .child("·"),
                                        )
                                        .child(
                                            div()
                                                .relative()
                                                .overflow_hidden()
                                                .flex_shrink_0()
                                                .when(summary.scroll_left > px(0.), |line| {
                                                    line.w(summary.client_width)
                                                        .min_w(summary.client_width)
                                                        .max_w(summary.client_width)
                                                })
                                                .font_weight(gpui::FontWeight::NORMAL)
                                                .text_color(summary_color)
                                                .child(rolling_reasoning_summary(
                                                    format!(
                                                        "reasoning-roll-{}-{generation}",
                                                        message.id
                                                    )
                                                    .into(),
                                                    summary.text,
                                                    summary.outgoing,
                                                    summary.scroll_left,
                                                    summary.outgoing_scroll_left,
                                                    text_size,
                                                    summary_color,
                                                ))
                                                .when(summary.masked, |line| {
                                                    let line_height = text_size * 2.;
                                                    line.child(reasoning_summary_edge(
                                                        ReasoningSummaryEdge::Leading,
                                                        surface,
                                                        line_height,
                                                    ))
                                                    .child(reasoning_summary_edge(
                                                        ReasoningSummaryEdge::Trailing,
                                                        surface,
                                                        line_height,
                                                    ))
                                                }),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .opacity(if expanded { 1. } else { 0.45 })
                                            .when(!expanded, |el| {
                                                el.group_hover(reasoning_group, |s| s.opacity(1.))
                                            })
                                            .child(
                                                Icon::new(Glyph::ChevronRight)
                                                    .size(px(16.))
                                                    .text_color(muted)
                                                    .rotate(gpui::radians(reasoning_radians)),
                                            ),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_tool_expansion(&toggle_id);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(format!("reasoning-annot-{r_ann_msg_id}"))
                            .ghost()
                            .xsmall()
                            .selected(r_ann_num.is_some())
                            .tooltip(self.tr(
                                "添加定向批注：对此段推理过程填写意见，将按 ①②③ 编号排入输入框随下一条消息精准发给助手",
                                "Add targeted annotation: attach numbered feedback on this reasoning step to your next prompt",
                            ))
                            .child(div().text_size(px(10.5)).child(r_ann_lbl))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_inline_annotation_editor_with_raw(
                                    crate::inline_annotations::AnnotationTargetKind::ReasoningStep,
                                    r_ann_key.clone(),
                                    r_ann_title.clone(),
                                    r_ann_excerpt.clone(),
                                    r_ann_raw_en.clone(),
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
            .when_some(live_preview, |view, preview| {
                view.child(
                    div()
                        .id(format!("reasoning-live-preview-{}", message.id))
                        .ml(px(8.))
                        .mt(px(4.))
                        .pl(px(12.))
                        .pr(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .border_l_2()
                        .border_color(rgb(c.workflow_active))
                        .bg(rgba(c.card_user_bg))
                        .max_h(px(76.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .text_size(self.ui_text(12.5))
                        .line_height(relative(1.45))
                        .text_color(rgba(c.foreground_subtle))
                        .child(preview)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_tool_expansion(&preview_toggle_id);
                            cx.notify();
                        })),
                )
            })
            .when(expanded, |view| {
                let scroll_id = format!("reasoning-scroll-{}", message.id);
                let scroll = self
                    .scroll_ui
                    .tool_output_scroll
                    .borrow_mut()
                    .entry(scroll_id.clone())
                    .or_default()
                    .clone();
                let follow = self
                    .scroll_ui
                    .reasoning_scroll_follow
                    .borrow_mut()
                    .entry(scroll_id.clone())
                    .or_insert_with(|| std::rc::Rc::new(std::cell::Cell::new(true)))
                    .clone();
                let wheel_scroll = scroll.clone();
                let wheel_follow = follow.clone();
                let scroll_top = -f32::from(scroll.offset().y);
                let max_scroll = f32::from(scroll.max_offset().y);
                let (mask_top, mask_bottom) = reasoning_scroll_mask(scroll_top, max_scroll);
                let surface = rgb(c.card_bg);
                let body_text_size = self.ui_text(13.);
                let pin_scroll = scroll.clone();
                let pin_follow = follow.clone();
                let pin_entity = cx.entity_id();
                view.child(
                    div()
                        .relative()
                        .mt(px(6.))
                        .ml(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgba(c.card_user_bg))
                        .v_flex()
                        .child(
                            div()
                                .w_full()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .px(px(12.))
                                .py(px(6.))
                                .border_b_1()
                                .border_color(rgba(c.settings_border))
                                .child(
                                    div()
                                        .text_size(self.ui_text(11.5))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(meta_label),
                                )
                                .child(
                                    Button::new(format!("reasoning-copy-{}", message.id))
                                        .ghost()
                                        .xsmall()
                                        .child(copy_reasoning_label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                copy_reasoning_text.clone(),
                                            ));
                                            this.status_message = this
                                                .tr("已复制思考过程", "Copied reasoning")
                                                .into();
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .relative()
                                .child(
                                    div()
                                        .id(scroll_id)
                                        .px(px(12.))
                                        .py(px(10.))
                                        .max_h(px(320.))
                                        .min_w_0()
                                        .overflow_y_scroll()
                                        .track_scroll(&scroll)
                                        .on_scroll(move |event: &gpui::ScrollEvent, window, cx| {
                                            let delta_y =
                                                event.delta.pixel_delta(window.line_height()).y
                                                    / px(1.);
                                            let offset = -wheel_scroll.offset().y / px(1.);
                                            let maximum = wheel_scroll.max_offset().y / px(1.);
                                            if delta_y != 0. {
                                                wheel_follow.set(reasoning_follow_after_wheel(
                                                    offset, maximum, delta_y,
                                                ));
                                            }
                                            if crate::transcript_scroll::nested_wheel_captures(
                                                delta_y, offset, maximum,
                                            ) {
                                                cx.stop_propagation();
                                            }
                                        })
                                        .text_size(body_text_size)
                                        .line_height(px(body_text_size.as_f32() * 1.55))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(gpui_kit::base::SelectableText::new(
                                            format!("reasoning-text-{}", message.id),
                                            reasoning.to_owned(),
                                        )),
                                )
                                .child(
                                    gpui::canvas(
                                        |_, _, _| (),
                                        move |_, _, _, cx| {
                                            if !pin_follow.get() {
                                                return;
                                            }
                                            let top = -f32::from(pin_scroll.offset().y);
                                            let maximum = f32::from(pin_scroll.max_offset().y);
                                            if maximum - top > REASONING_BOTTOM_LOCK {
                                                let offset = pin_scroll.offset();
                                                pin_scroll
                                                    .set_offset(point(offset.x, px(-maximum)));
                                                cx.notify(pin_entity);
                                            }
                                        },
                                    )
                                    .absolute()
                                    .w(px(0.))
                                    .h(px(0.)),
                                )
                                .when(mask_top, |body| {
                                    body.child(reasoning_scroll_fade(true, surface))
                                })
                                .when(mask_bottom, |body| {
                                    body.child(reasoning_scroll_fade(false, surface))
                                }),
                        ),
                )
            })
            .when(!expanded, |view| {
                if let Some(follow) = self
                    .scroll_ui
                    .reasoning_scroll_follow
                    .borrow()
                    .get(&format!("reasoning-scroll-{}", message.id))
                {
                    follow.set(true);
                }
                view
            });
        view
    }

    pub(super) fn compute_readonly_probe_milestone(
        &self,
        message_id: &str,
    ) -> Option<(usize, usize)> {
        let msgs = &self.session.messages;
        let idx = msgs.iter().position(|m| m.id == message_id)?;
        let is_ro_msg = |m: &Message| -> Option<Option<String>> {
            let tr = m.tool_result.as_ref()?;
            if tr.is_error || !crate::inline_annotations::is_readonly_exploration_tool(&tr.name) {
                return None;
            }
            Some(
                m.files
                    .as_ref()
                    .and_then(|f| f.first().cloned())
                    .or_else(|| {
                        tr.output
                            .lines()
                            .next()
                            .map(|l| l.chars().take(48).collect())
                    }),
            )
        };
        is_ro_msg(&msgs[idx])?;
        // Only display the milestone summary on the last message of a consecutive read-only probe streak (>= 2).
        if idx + 1 < msgs.len() && is_ro_msg(&msgs[idx + 1]).is_some() {
            return None;
        }
        let mut count = 0usize;
        let mut distinct_targets: HashSet<String> = HashSet::new();
        let mut cur = idx;
        while let Some(maybe_target) = is_ro_msg(&msgs[cur]) {
            count += 1;
            if let Some(t) = maybe_target.filter(|s| !s.trim().is_empty()) {
                distinct_targets.insert(t);
            }
            if cur == 0 {
                break;
            }
            // Skip assistant carrier messages that only emitted tool_calls without prose.
            if cur >= 2
                && msgs[cur - 1].role == cnx_runtime::Role::Assistant
                && msgs[cur - 1].content.trim().is_empty()
                && is_ro_msg(&msgs[cur - 2]).is_some()
            {
                cur -= 2;
                continue;
            }
            cur -= 1;
        }
        (count >= 2).then_some((count, distinct_targets.len()))
    }
}

#[cfg(test)]
mod mention_chip_tests {
    use super::extract_inline_prompt_mentions;

    #[std::prelude::v1::test]
    fn inline_prompt_mentions_extracts_command_file_and_skill_tokens() {
        let chips = extract_inline_prompt_mentions(
            "/review check @crates/cnx-desktop/src/main.rs with $ashare-strategy-reviewer and user@example.com",
        );
        assert_eq!(chips.len(), 3);
        assert_eq!(chips[0].kind, "command");
        assert_eq!(chips[0].label, "/review");
        assert_eq!(chips[1].kind, "file");
        assert_eq!(chips[1].label, "crates/cnx-desktop/src/main.rs");
        assert_eq!(chips[2].kind, "skill");
        assert_eq!(chips[2].label, "ashare-strategy-reviewer");
    }
}
