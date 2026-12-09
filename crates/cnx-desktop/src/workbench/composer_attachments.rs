use super::*;

impl PiDesktopApp {
    pub(super) fn append_composer_suggestions_and_header(
        &self,
        col: Div,
        empty: bool,
        draft_text: &str,
        popup_data: Option<&Arc<ComposerPopupData>>,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Div {
        col.when(
            popup_data.as_ref().is_some_and(|p| {
                !p.slash_suggestions.is_empty()
                    || !p.custom_slash_suggestions.is_empty()
                    || !p.mcp_slash_suggestions.is_empty()
            }),
            |col| {
                let popup = popup_data.as_ref().expect("checked");
                let is_zh = self.language == Language::Chinese;
                col.child(
                    div()
                        .id("slash-command-suggestions")
                        .w_full()
                        .mb(px(6.))
                        .p(px(4.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgb(c.card_bg))
                        .shadow_md()
                        .v_flex()
                        .gap(px(2.))
                        .children(popup.slash_suggestions.iter().map(|spec| {
                            let insert_cmd = format!("/{} ", spec.name);
                            let summary = if is_zh {
                                spec.summary_zh
                            } else {
                                spec.summary_en
                            };
                            Button::new(format!("slash-opt-{}", spec.name))
                                .ghost()
                                .small()
                                .h_auto()
                                .w_full()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .justify_start()
                                .child(
                                    div()
                                        .w_full()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_medium()
                                                .text_size(self.ui_text(13.))
                                                .text_color(rgb(c.text_primary))
                                                .child(format!("/{}", spec.name)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(self.ui_text(12.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(summary),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(self.ui_text(11.))
                                                .text_color(rgba(c.foreground_subtlest))
                                                .child(spec.usage),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.input_state.update(cx, |input, cx| {
                                        input.set_value(insert_cmd.clone(), window, cx);
                                        input.focus(window, cx);
                                    });
                                    this.draft_state
                                        .drafts
                                        .insert(this.session.id.clone(), insert_cmd.clone());
                                    cx.notify();
                                }))
                        }))
                        .children(popup.custom_slash_suggestions.iter().map(|tmpl| {
                            let insert_cmd = format!("/{} ", tmpl.name);
                            let tmpl_desc = tmpl.localized_description(is_zh).to_string();
                            Button::new(format!("cslash-opt-{}", tmpl.name))
                                .ghost()
                                .small()
                                .h_auto()
                                .w_full()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .justify_start()
                                .child(
                                    div()
                                        .w_full()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_medium()
                                                .text_size(self.ui_text(13.))
                                                .text_color(rgb(c.link))
                                                .child(format!("/{}", tmpl.name)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(self.ui_text(12.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(tmpl_desc),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.input_state.update(cx, |input, cx| {
                                        input.set_value(insert_cmd.clone(), window, cx);
                                        input.focus(window, cx);
                                    });
                                    this.draft_state
                                        .drafts
                                        .insert(this.session.id.clone(), insert_cmd.clone());
                                    cx.notify();
                                }))
                        }))
                        .children(popup.mcp_slash_suggestions.iter().map(
                            |(srv_id, srv_name, p)| {
                                let srv_name = srv_name.clone();
                                let cmd = format!("mcp:{srv_id}:{}", p.name);
                                let insert_cmd = format!("/{cmd} ");
                                let arg_hint: String = p
                                    .arguments
                                    .iter()
                                    .map(|a| {
                                        if a.required {
                                            format!("{}*=...", a.name)
                                        } else {
                                            format!("[{}=...]", a.name)
                                        }
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                let desc_text = if p.description.trim().is_empty() {
                                    if arg_hint.is_empty() {
                                        p.name.clone()
                                    } else {
                                        arg_hint
                                    }
                                } else if arg_hint.is_empty() {
                                    p.description.clone()
                                } else {
                                    format!("{} · {}", p.description, arg_hint)
                                };
                                Button::new(format!("mcpslash-opt-{cmd}"))
                                    .ghost()
                                    .small()
                                    .h_auto()
                                    .w_full()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .justify_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(10.))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .font_medium()
                                                    .text_size(self.ui_text(13.))
                                                    .text_color(rgb(c.link))
                                                    .child(format!("/{cmd}")),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(rgba(c.shortcut_bg))
                                                    .text_size(px(10.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(format!("MCP · {srv_name}")),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(desc_text),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.input_state.update(cx, |input, cx| {
                                            input.set_value(insert_cmd.clone(), window, cx);
                                            input.focus(window, cx);
                                        });
                                        this.draft_state
                                            .drafts
                                            .insert(this.session.id.clone(), insert_cmd.clone());
                                        cx.notify();
                                    }))
                            },
                        )),
                )
            },
        )
        .when(
            popup_data
                .as_ref()
                .is_some_and(|p| !p.skill_suggestions.is_empty()),
            |col| {
                let popup = popup_data.as_ref().expect("checked");
                let is_zh = self.language == Language::Chinese;
                let token_start = popup.skill_mention_token.unwrap_or(0);
                let cleaned_draft = mentions::strip_active_mention(draft_text, token_start);
                col.child(
                    div()
                        .id("skill-mention-suggestions")
                        .w_full()
                        .mb(px(6.))
                        .p(px(4.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgb(c.card_bg))
                        .shadow_md()
                        .v_flex()
                        .gap(px(2.))
                        .children(popup.skill_suggestions.iter().map(|skill| {
                            let skill_id = skill.id.clone();
                            let name = skill.localized_name(is_zh).to_string();
                            let desc = skill.localized_description(is_zh).to_string();
                            let next_text = cleaned_draft.clone();
                            Button::new(format!("skill-mention-opt-{}", skill.id))
                                .ghost()
                                .small()
                                .h_auto()
                                .w_full()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .justify_start()
                                .child(
                                    div()
                                        .w_full()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .min_w_0()
                                        .child(
                                            Icon::new(Glyph::WandSparkles)
                                                .size(px(14.))
                                                .flex_shrink_0()
                                                .text_color(rgba(c.foreground_subtle)),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_medium()
                                                .text_size(self.ui_text(13.))
                                                .text_color(rgb(c.text_primary))
                                                .child(format!("${}", skill.id)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(self.ui_text(12.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(format!("{name} · {desc}")),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.input_state.update(cx, |input, cx| {
                                        input.set_value(next_text.clone(), window, cx);
                                        input.focus(window, cx);
                                    });
                                    this.draft_state
                                        .drafts
                                        .insert(this.session.id.clone(), next_text.clone());
                                    this.attach_draft_skill_inline(skill_id.clone(), cx);
                                }))
                        })),
                )
            },
        )
        .when(
            popup_data.as_ref().is_some_and(|p| {
                !p.virtual_mention_suggestions.is_empty()
                    || !p.dynamic_at_suggestions.is_empty()
                    || !p.file_suggestions.is_empty()
            }),
            |col| {
                let popup = popup_data.as_ref().expect("checked");
                let token_start = popup.file_mention_token.unwrap_or(0);
                let cleaned_draft = mentions::strip_active_mention(draft_text, token_start);
                let is_zh = self.language == Language::Chinese;
                col.child(
                    div()
                        .id("file-mention-suggestions")
                        .w_full()
                        .mb(px(6.))
                        .p(px(4.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgba(c.settings_border))
                        .bg(rgb(c.card_bg))
                        .shadow_md()
                        .v_flex()
                        .gap(px(2.))
                        .children(popup.virtual_mention_suggestions.iter().enumerate().map(
                            |(vidx, spec)| {
                                let next_text = if cleaned_draft.is_empty() {
                                    format!("{} ", spec.token)
                                } else {
                                    format!("{cleaned_draft}{} ", spec.token)
                                };
                                let lbl = if is_zh { spec.label_zh } else { spec.label_en };
                                let desc = if is_zh { spec.desc_zh } else { spec.desc_en };
                                Button::new(format!("v-mention-opt-{vidx}"))
                                    .ghost()
                                    .small()
                                    .h_auto()
                                    .w_full()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .justify_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .min_w_0()
                                            .child(
                                                Icon::new(Glyph::Sparkles)
                                                    .size(px(14.))
                                                    .flex_shrink_0()
                                                    .text_color(rgb(c.link)),
                                            )
                                            .child(
                                                div()
                                                    .font_medium()
                                                    .text_size(self.ui_text(13.))
                                                    .child(lbl),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(desc),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.input_state.update(cx, |input, cx| {
                                            input.set_value(next_text.clone(), window, cx);
                                            input.focus(window, cx);
                                        });
                                        this.draft_state
                                            .drafts
                                            .insert(this.session.id.clone(), next_text.clone());
                                        cx.notify();
                                    }))
                            },
                        ))
                        .children(popup.dynamic_at_suggestions.iter().enumerate().map(
                            |(didx, (tok, desc))| {
                                let tok = tok.clone();
                                let desc = desc.clone();
                                let next_text = if cleaned_draft.is_empty() {
                                    format!("{tok} ")
                                } else {
                                    format!("{cleaned_draft}{tok} ")
                                };
                                Button::new(format!("dyn-mention-opt-{didx}"))
                                    .ghost()
                                    .small()
                                    .h_auto()
                                    .w_full()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .justify_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .min_w_0()
                                            .child(
                                                Icon::new(Glyph::Sparkles)
                                                    .size(px(14.))
                                                    .flex_shrink_0()
                                                    .text_color(rgb(c.accent_green)),
                                            )
                                            .child(
                                                div()
                                                    .font_medium()
                                                    .text_size(self.ui_text(13.))
                                                    .child(tok),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(desc),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.input_state.update(cx, |input, cx| {
                                            input.set_value(next_text.clone(), window, cx);
                                            input.focus(window, cx);
                                        });
                                        this.draft_state
                                            .drafts
                                            .insert(this.session.id.clone(), next_text.clone());
                                        cx.notify();
                                    }))
                            },
                        ))
                        .children(popup.file_suggestions.iter().enumerate().map(
                            |(idx, rel_path)| {
                                let rel = rel_path.clone();
                                let basename = rel_path
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or(rel_path.as_str())
                                    .to_string();
                                let next_text = cleaned_draft.clone();
                                Button::new(format!("file-mention-opt-{idx}"))
                                    .ghost()
                                    .small()
                                    .h_auto()
                                    .w_full()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .justify_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .min_w_0()
                                            .child(
                                                Icon::new(Glyph::FileText)
                                                    .size(px(14.))
                                                    .flex_shrink_0()
                                                    .text_color(rgba(c.foreground_subtle)),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .font_medium()
                                                    .text_size(self.ui_text(13.))
                                                    .text_color(rgb(c.text_primary))
                                                    .child(basename),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(self.ui_text(12.))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(rel.clone()),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.input_state.update(cx, |input, cx| {
                                            input.set_value(next_text.clone(), window, cx);
                                            input.focus(window, cx);
                                        });
                                        this.draft_state
                                            .drafts
                                            .insert(this.session.id.clone(), next_text.clone());
                                        this.attach_draft_file(rel.clone(), cx);
                                    }))
                            },
                        )),
                )
            },
        )
        .rounded(px(16.))
        .when(empty, |card| {
            card.bg(if Theme::global(cx).is_dark() {
                rgb(0x222222)
            } else {
                rgba(c.selected)
            })
            .shadow_xs()
            .child(
                composer_context_header().child(
                    self.project_menu(
                        composer_workspace_button(
                            projects::project_name(&self.workspace_dir),
                            self.ui_text(14.),
                            c,
                        )
                        .custom(
                            ButtonCustomVariant::new(cx)
                                .color(rgba(0x00000000).into())
                                .foreground(rgb(c.text_primary).into())
                                .hover(rgba(c.workflow_node_hover).into())
                                .active(rgba(c.workflow_node_hover).into()),
                        )
                        .tooltip(self.workspace_dir.display().to_string()),
                        cx,
                    ),
                ),
            )
        })
    }

    pub(super) fn append_composer_attachments(
        &self,
        surface: gpui::Stateful<Div>,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let attached_skills = self.active_draft_skills();
        let attached_files = self.active_draft_files();
        let attached_images = self.active_draft_images();
        let attached_pasted = self.active_draft_pasted_snippets();
        let composer_inspect_hint = self.tr("点击查看说明", "Click to view instructions");
        let composer_remove_label = self.tr("移除技能", "Remove skill");
        let composer_remove_file_label = self.tr("移除文件", "Remove file");
        let composer_remove_image_label = self.tr("移除图片", "Remove image");
        let composer_busy = self.is_executing;
        let show_vision_guard =
            !attached_images.is_empty() && self.active_model_capabilities().vision.is_unsupported();
        let active_model_for_guard = self.effective_model_id();
        let fallback_vision_model = show_vision_guard
            .then(|| self.first_enabled_vision_model_key())
            .flatten();
        surface
            .when(show_vision_guard, |surface| {
                let msg = if self.language == Language::Chinese {
                    format!(
                        "当前模型 ({}) 不支持图像输入，继续发送可能报错或被忽略。",
                        active_model_for_guard
                    )
                } else {
                    format!(
                        "Current model ({}) does not support image input.",
                        active_model_for_guard
                    )
                };
                surface.child(
                    div()
                        .id("composer-vision-warning")
                        .w_full()
                        .min_w_0()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgba(c.workflow_error))
                        .bg(rgba(c.card_user_bg))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .min_w_0()
                                .flex_1()
                                .child(
                                    Icon::new(Glyph::Info)
                                        .size(px(13.))
                                        .flex_shrink_0()
                                        .text_color(rgb(c.workflow_error)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(self.ui_text(11.5))
                                        .text_color(rgb(c.text_primary))
                                        .child(msg),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(4.))
                                .when_some(fallback_vision_model.clone(), |row, (v_key, v_name)| {
                                    let btn_lbl = if self.language == Language::Chinese {
                                        format!("切换 {v_name}")
                                    } else {
                                        format!("Switch to {v_name}")
                                    };
                                    row.child(
                                        Button::new("composer-vision-switch-btn")
                                            .ghost()
                                            .xsmall()
                                            .disabled(composer_busy)
                                            .child(btn_lbl)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.select_managed_model(&v_key, window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("composer-vision-clear-imgs")
                                        .ghost()
                                        .xsmall()
                                        .disabled(composer_busy)
                                        .child(self.tr("移除图片", "Remove images"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.draft_state.draft_images.remove(&this.session.id);
                                            this.notify_composer(cx);
                                        })),
                                ),
                        ),
                )
            })
                            .when(
                                !attached_skills.is_empty()
                                    || !attached_files.is_empty()
                                    || !attached_images.is_empty()
                                    || !attached_pasted.is_empty(),
                                |surface| {
                                surface.child(
                                    div()
                                        .id("composer-attached-skills")
                                        .w_full()
                                        .min_w_0()
                                        .h_flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.))
                                        .children(attached_skills.iter().map(|skill_id| {
                                            let display_name = self.skill_display_name(skill_id);
                                            let inspect_id = skill_id.clone();
                                            let remove_id = skill_id.clone();
                                            let tooltip = format!(
                                                "{display_name} · {composer_inspect_hint}"
                                            );
                                            div()
                                                .id(format!("composer-skill-chip-{skill_id}"))
                                                .h(px(24.))
                                                .max_w(px(260.))
                                                .min_w_0()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .pl(px(8.))
                                                .pr(px(4.))
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgba(c.dock_border))
                                                .bg(rgba(c.card_user_bg))
                                                .child(
                                                    Button::new(format!(
                                                        "composer-skill-inspect-{skill_id}"
                                                    ))
                                                    .ghost()
                                                    .small()
                                                    .h(px(20.))
                                                    .p_0()
                                                    .min_w_0()
                                                    .tooltip(tooltip)
                                                    .accessibility_label(display_name.clone())
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .min_w_0()
                                                            .child(
                                                                Icon::new(Glyph::WandSparkles)
                                                                    .size(px(12.))
                                                                    .flex_shrink_0()
                                                                    .text_color(rgba(
                                                                        c.foreground_subtle,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(self.ui_text(12.))
                                                                    .text_color(rgb(c.text_primary))
                                                                    .child(display_name),
                                                            ),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            if let Some(skill) = this
                                                                .skill_registry
                                                                .get(&inspect_id)
                                                                .cloned()
                                                            {
                                                                this.open_skill_detail(
                                                                    &skill, window, cx,
                                                                );
                                                            }
                                                        },
                                                    )),
                                                )
                                                .child(
                                                    Button::new(format!(
                                                        "composer-skill-remove-{skill_id}"
                                                    ))
                                                    .ghost()
                                                    .small()
                                                    .h(px(18.))
                                                    .w(px(18.))
                                                    .p_0()
                                                    .rounded_full()
                                                    .flex_shrink_0()
                                                    .tooltip(composer_remove_label)
                                                    .accessibility_label(composer_remove_label)
                                                    .disabled(composer_busy)
                                                    .child(
                                                        Icon::new(Glyph::X)
                                                            .size(px(12.))
                                                            .text_color(rgba(c.foreground_subtle)),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.detach_draft_skill(&remove_id, cx);
                                                        },
                                                    )),
                                                )
                                        }))
                                        .children(attached_files.iter().enumerate().map(
                                            |(idx, rel_path)| {
                                                let short_name = rel_path
                                                    .rsplit('/')
                                                    .next()
                                                    .unwrap_or(rel_path)
                                                    .to_string();
                                                let remove_path = rel_path.clone();
                                                let tooltip = rel_path.clone();
                                                div()
                                                    .id(format!("composer-file-chip-{idx}"))
                                                    .h(px(24.))
                                                    .max_w(px(260.))
                                                    .min_w_0()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .pl(px(8.))
                                                    .pr(px(4.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgba(c.dock_border))
                                                    .bg(rgba(c.card_user_bg))
                                                    .tooltip(move |window, cx| {
                                                        gpui_kit::component::tooltip::Tooltip::new(
                                                            tooltip.clone(),
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .min_w_0()
                                                            .child(
                                                                Icon::new(Glyph::FileText)
                                                                    .size(px(12.))
                                                                    .flex_shrink_0()
                                                                    .text_color(rgba(
                                                                        c.foreground_subtle,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(self.ui_text(12.))
                                                                    .text_color(rgb(c.text_primary))
                                                                    .child(short_name),
                                                            ),
                                                    )
                                                    .child(
                                                        Button::new(format!(
                                                            "composer-file-remove-{idx}"
                                                        ))
                                                        .ghost()
                                                        .small()
                                                        .h(px(18.))
                                                        .w(px(18.))
                                                        .p_0()
                                                        .rounded_full()
                                                        .flex_shrink_0()
                                                        .tooltip(composer_remove_file_label)
                                                        .accessibility_label(
                                                            composer_remove_file_label,
                                                        )
                                                        .disabled(composer_busy)
                                                        .child(
                                                            Icon::new(Glyph::X)
                                                                .size(px(12.))
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                )),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.detach_draft_file(
                                                                    &remove_path,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                    )
                                            },
                                        ))
                                        .children(attached_images.iter().enumerate().filter_map(
                                            |(idx, img_att)| {
                                                let key =
                                                    format!("draft-img-{}-{idx}", self.session.id);
                                                let img_res =
                                                    self.cached_tool_image(&key, img_att)?;
                                                Some(
                                                    div()
                                                        .id(format!("composer-image-chip-{idx}"))
                                                        .relative()
                                                        .w(px(44.))
                                                        .h(px(44.))
                                                        .rounded(px(8.))
                                                        .overflow_hidden()
                                                        .border_1()
                                                        .border_color(rgba(c.dock_border))
                                                        .bg(rgb(c.card_bg))
                                                        .child(
                                                            gpui::img(gpui::ImageSource::Image(
                                                                img_res,
                                                            ))
                                                            .w_full()
                                                            .h_full()
                                                            .object_fit(gpui::ObjectFit::Cover),
                                                        )
                                                        .child(
                                                            Button::new(format!(
                                                                "composer-image-remove-{idx}"
                                                            ))
                                                            .ghost()
                                                            .small()
                                                            .w(px(16.))
                                                            .h(px(16.))
                                                            .p_0()
                                                            .rounded_full()
                                                            .bg(rgba(c.root_bg))
                                                            .absolute()
                                                            .top(px(2.))
                                                            .right(px(2.))
                                                            .tooltip(composer_remove_image_label)
                                                            .disabled(composer_busy)
                                                            .child(
                                                                Icon::new(Glyph::X)
                                                                    .size(px(10.))
                                                                    .text_color(rgb(
                                                                        c.text_primary
                                                                    )),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.detach_draft_image(
                                                                        idx, cx,
                                                                    );
                                                                },
                                                            )),
                                                        ),
                                                )
                                            },
                                        ))
                                        .children(attached_pasted.iter().enumerate().map(
                                            |(idx, chip)| {
                                                let cid_toggle = chip.id.clone();
                                                let cid_rm = chip.id.clone();
                                                let is_open = self.draft_state.expanded_pasted_snippet_id.as_deref() == Some(chip.id.as_str());
                                                let is_file_chip = chip.id.starts_with("file-");
                                                let label = if is_file_chip {
                                                    format!("{} · {}L", chip.title, chip.line_count)
                                                } else {
                                                    format!("Pasted · {}L · {}", chip.line_count, chip.title)
                                                };
                                                div()
                                                    .id(format!("composer-pasted-chip-{idx}"))
                                                    .h(px(24.))
                                                    .max_w(px(260.))
                                                    .min_w_0()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .pl(px(8.))
                                                    .pr(px(4.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(if is_open {
                                                        rgb(c.link)
                                                    } else {
                                                        rgba(c.dock_border)
                                                    })
                                                    .bg(rgba(c.card_user_bg))
                                                    .child(
                                                        Button::new(format!("composer-pasted-open-{idx}"))
                                                            .ghost()
                                                            .small()
                                                            .h(px(20.))
                                                            .p_0()
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .h_flex()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .min_w_0()
                                                                    .when(is_file_chip, |row| {
                                                                        row.child(
                                                                            Icon::new(Glyph::FileText)
                                                                                .size(px(12.))
                                                                                .flex_shrink_0()
                                                                                .text_color(rgba(
                                                                                    c.foreground_subtle,
                                                                                )),
                                                                        )
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .min_w_0()
                                                                            .truncate()
                                                                            .text_size(self.ui_text(11.5))
                                                                            .text_color(rgb(c.text_primary))
                                                                            .child(label),
                                                                    ),
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.draft_state.expanded_pasted_snippet_id =
                                                                    if this.draft_state.expanded_pasted_snippet_id.as_deref() == Some(cid_toggle.as_str()) {
                                                                        None
                                                                    } else {
                                                                        Some(cid_toggle.clone())
                                                                    };
                                                                this.notify_composer(cx);
                                                            })),
                                                    )
                                                    .child(
                                                        Button::new(format!("composer-pasted-rm-{idx}"))
                                                            .ghost()
                                                            .small()
                                                            .h(px(18.))
                                                            .w(px(18.))
                                                            .p_0()
                                                            .rounded_full()
                                                            .disabled(composer_busy)
                                                            .child(
                                                                Icon::new(Glyph::X)
                                                                    .size(px(12.))
                                                                    .text_color(rgba(c.foreground_subtle)),
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.remove_pasted_snippet_chip(&cid_rm, cx);
                                                            })),
                                                    )
                                            },
                                        )),
                                )
                                .when_some(
                                    self.draft_state.expanded_pasted_snippet_id
                                        .as_ref()
                                        .and_then(|eid| attached_pasted.iter().find(|p| &p.id == eid).cloned()),
                                    |surface, chip| {
                                        let cid_inline = chip.id.clone();
                                        let preview_body: String = chip.content.chars().take(1800).collect();
                                        surface.child(
                                            div()
                                                .p_2()
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(rgb(c.link))
                                                .bg(rgb(c.panel_bg))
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
                                                                    "{} ({} lines / {} bytes)",
                                                                    chip.title, chip.line_count, chip.byte_len
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .h_flex()
                                                                .gap(px(4.))
                                                                .child(
                                                                    Button::new("composer-pasted-inline-btn")
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .child(self.tr("展开到输入框", "Inline"))
                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                            this.expand_pasted_snippet_into_composer(&cid_inline, window, cx);
                                                                        })),
                                                                )
                                                                .child(
                                                                    Button::new("composer-pasted-close-btn")
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .child("×")
                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                            this.draft_state.expanded_pasted_snippet_id = None;
                                                                            this.notify_composer(cx);
                                                                        })),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("composer-pasted-preview-scroll")
                                                        .max_h(px(120.))
                                                        .overflow_y_scroll()
                                                        .font_family(cx.theme().mono_font_family.clone())
                                                        .text_size(px(10.5))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(preview_body),
                                                ),
                                        )
                                    },
                                )
                            })
                            .when_some(
                                self.draft_state.attachment_notice.clone(),
                                |surface, notice| {
                                    surface.child(
                                        div()
                                            .id("composer-attachment-notice")
                                            .w_full()
                                            .min_w_0()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.))
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(rgba(c.dock_border))
                                            .bg(rgba(c.card_user_bg))
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .min_w_0()
                                                    .flex_1()
                                                    .child(
                                                        Icon::new(Glyph::Info)
                                                            .size(px(13.))
                                                            .flex_shrink_0()
                                                            .text_color(rgba(c.foreground_subtle)),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .flex_1()
                                                            .truncate()
                                                            .text_size(self.ui_text(11.5))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(notice),
                                                    ),
                                            )
                                            .child(
                                                Button::new("composer-attachment-notice-close")
                                                    .ghost()
                                                    .xsmall()
                                                    .h(px(18.))
                                                    .w(px(18.))
                                                    .p_0()
                                                    .flex_shrink_0()
                                                    .child(
                                                        Icon::new(Glyph::X)
                                                            .size(px(11.))
                                                            .text_color(rgba(c.foreground_subtle)),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.clear_attachment_notice(cx);
                                                    })),
                                            ),
                                    )
                                },
                            )
    }
}
