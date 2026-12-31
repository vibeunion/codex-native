use super::*;

impl PiDesktopApp {
    pub(super) fn message(
        &self,
        message: &Message,
        render_index: &CachedTranscriptRenderIndex,
        content_width: Pixels,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.transcript_ui.thread_view_filter != ThreadViewFilter::All {
            let pinned_ids = self
                .preferences
                .pinned_message_ids
                .get(&self.session.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if !message_matches_thread_filter(
                message,
                self.transcript_ui.thread_view_filter,
                pinned_ids,
            ) {
                return div().into_any_element();
            }
        }
        if let Some(guard) = transcript_ux::resolve_system_guard_for_message(
            message,
            self.language == Language::Chinese,
        ) {
            return self.render_system_guard_card(&message.id, &guard, c, cx);
        }
        let user = message.role == cnx_runtime::Role::User;
        let inner_gap = if message.content.trim().is_empty() {
            px(6.)
        } else {
            px(10.)
        };
        let mut view = div().w_full().min_w_0().v_flex().gap(inner_gap);
        if user {
            return self.render_user_message(message, view, content_width, c, window, cx);
        }
        if let Some(tool) = &message.tool_result {
            return self.render_tool_result_message(
                message,
                tool,
                render_index,
                view,
                content_width,
                c,
                window,
                cx,
            );
        }
        let last_message_id = render_index.last_message_id.as_deref();
        if let Some(reasoning) = &message.reasoning {
            view = self.append_reasoning_section(
                message,
                reasoning,
                last_message_id,
                view,
                content_width,
                c,
                window,
                cx,
            );
        }
        if let Some(calls) = &message.tool_calls {
            let ws_dir = self.active_workspace_dir();
            for call in calls {
                let finished = render_index.completed_tool_ids.contains(call.id.as_str());
                if !finished {
                    let copy = tool_summary_copy(
                        &call.name,
                        Some(&call.arguments),
                        if self.is_executing {
                            ToolSummaryPhase::Running
                        } else {
                            ToolSummaryPhase::Stopped
                        },
                    );
                    let emphasis = if self.is_executing {
                        if self.preferences.reduced_motion {
                            KindEmphasis::Running
                        } else {
                            KindEmphasis::Sweep(format!("tool-sweep-{}", call.id).into())
                        }
                    } else {
                        KindEmphasis::Quiet
                    };
                    let (mut summary, _) = self.present_summary(copy, None, emphasis);
                    summary.id_key = call.id.clone().into();
                    summary.is_dark = Theme::global(cx).is_dark();
                    summary.file_path =
                        tool_file_path_for_display(&call.name, Some(&call.arguments)).map(|raw| {
                            transcript_ux::format_tool_path_for_display(&raw, &ws_dir)
                                .inline_display
                        });
                    summary.diff_counts = inline_diff_cards::extract_tool_edit_diff_stats(
                        &call.name,
                        Some(&call.arguments),
                        None,
                    );
                    view = view.child(tool_summary_content(&summary, c));
                    if self.is_executing {
                        if let Some(live_tail) = self
                            .active_runs
                            .get(&self.session.id)
                            .and_then(|run| run.live_tool_outputs.get(&call.id))
                            .filter(|s| !s.is_empty())
                        {
                            let lines: Vec<&str> = live_tail.lines().collect();
                            let start = lines.len().saturating_sub(12);
                            let preview = lines[start..].join("\n");
                            view = view.child(
                                div()
                                    .id(format!("live-tool-output-{}", call.id))
                                    .w_full()
                                    .mt(px(4.))
                                    .px_3()
                                    .py_2()
                                    .max_h(px(180.))
                                    .overflow_y_scroll()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgba(c.card_border))
                                    .bg(rgba(c.card_user_bg))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(self.ui_text(11.5))
                                    .line_height(relative(1.45))
                                    .text_color(rgba(c.foreground_subtle))
                                    .whitespace_normal()
                                    .child(preview),
                            );
                        }
                    }
                }
            }
        }
        let streaming = assistant_message_is_streaming(
            self.is_executing,
            last_message_id == Some(message.id.as_str()),
            &message.role,
        );
        let copy_text = message.content.trim().to_string();
        let message_id = message.id.clone();
        let time_label = message_time_label(message.timestamp, self.language == Language::Chinese);
        let show_actions = !streaming && !copy_text.is_empty();
        let work_before_text = message
            .reasoning
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty())
            || message.tool_calls.as_ref().is_some_and(|calls| {
                calls
                    .iter()
                    .any(|call| !render_index.completed_tool_ids.contains(call.id.as_str()))
            });
        // The work cluster uses the 16px flex gap. Prose after it is a separate
        // flow item, so add the remaining 4px to reach the 20px turn gap.
        let is_compacted_card = transcript_ux::is_compaction_summary_message(message);
        let compaction_expanded = is_compacted_card
            && self
                .transcript_ui
                .expanded_compaction_ids
                .contains(&message_id);
        let rendered = view.when(!copy_text.is_empty(), |view| {
            if is_compacted_card {
                let first_line = copy_text
                    .lines()
                    .next()
                    .unwrap_or("[Compacted history]")
                    .to_string();
                let approx_tok = copy_text.chars().count().div_ceil(4);
                let toggle_cid = message_id.clone();
                let copy_summary_text = copy_text.clone();
                let copy_summary_id = message_id.clone();
                return view.child(
                    div()
                        .w_full()
                        .p_3()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgba(c.card_user_bg))
                        .v_flex()
                        .gap_2()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(5.))
                                                .bg(rgb(c.card_bg))
                                                .text_size(px(10.))
                                                .font_semibold()
                                                .text_color(rgb(c.link))
                                                .child(self.tr("压缩摘要", "Compaction Summary")),
                                        )
                                        .child(
                                            div()
                                                .text_size(self.ui_text(12.))
                                                .font_medium()
                                                .text_color(rgb(c.text_primary))
                                                .child(format!("{first_line} (~{approx_tok} tok)")),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            Button::new(format!("compact-copy-{copy_summary_id}"))
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("复制摘要", "Copy"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            copy_summary_text.clone(),
                                                        ),
                                                    );
                                                    this.transcript_ui.copied_message =
                                                        Some(copy_summary_id.clone());
                                                    this.arm_copy_reset(
                                                        copy_summary_id.clone(),
                                                        cx,
                                                    );
                                                    this.notify_transcript(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("compact-toggle-{message_id}"))
                                                .secondary()
                                                .xsmall()
                                                .child(if compaction_expanded {
                                                    self.tr("收起", "Collapse")
                                                } else {
                                                    self.tr("展开详情", "Expand")
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if !this
                                                        .transcript_ui
                                                        .expanded_compaction_ids
                                                        .remove(&toggle_cid)
                                                    {
                                                        this.transcript_ui
                                                            .expanded_compaction_ids
                                                            .insert(toggle_cid.clone());
                                                    }
                                                    this.notify_transcript(cx);
                                                })),
                                        ),
                                ),
                        )
                        .when(compaction_expanded, |card| {
                            card.child(div().p_2().rounded(px(6.)).bg(rgb(c.card_bg)).children(
                                self.render_assistant_content(
                                    &message_id,
                                    &copy_text,
                                    c,
                                    false,
                                    cx,
                                ),
                            ))
                        }),
                );
            }
            let (assistant_elements, has_table) = self.render_assistant_content_with_meta(
                &message_id,
                &copy_text,
                c,
                !self.preferences.reduced_motion && streaming,
                cx,
            );
            // Interim prose of the running turn: label it so it is not mistaken
            // for the final answer while the agent keeps working.
            let has_elements = !assistant_elements.is_empty();
            let interim_step = self.is_executing
                && !streaming
                && has_elements
                && !copy_text.is_empty()
                && render_index.interim_assistant_ids.contains(&message_id);
            view.when(has_elements, |v| {
                v.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .when(work_before_text, |text| text.mt(px(2.)))
                        .children(assistant_elements)
                        .when(interim_step, |column| {
                            column.child(
                                div()
                                    .mt(px(2.))
                                    .text_size(self.ui_text(11.))
                                    .line_height(px(16.))
                                    .text_color(rgba(c.foreground_subtlest))
                                    .child(self.tr(
                                        "阶段性回复 · 本轮仍在继续",
                                        "Interim update · turn still running",
                                    )),
                            )
                        })
                        .when(show_actions, |column| {
                            column.child(self.message_actions(
                                &message_id,
                                copy_text.into(),
                                message.pinned,
                                has_table,
                                time_label,
                                c,
                                window,
                                cx,
                            ))
                        }),
                )
            })
        });
        if show_actions {
            self.track_message_hover(message_id, rendered, cx)
                .into_any_element()
        } else {
            rendered.into_any_element()
        }
    }
}
