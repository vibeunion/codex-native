use super::*;

impl PiDesktopApp {
    #[allow(
        clippy::too_many_arguments,
        reason = "GPUI action bar keeps explicit message state, theme, window, and context inputs"
    )]
    pub(super) fn message_actions(
        &self,
        message_id: &str,
        text: SharedString,
        is_pinned: bool,
        has_table: bool,
        time_label: Option<String>,
        c: &ThemeColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let focus = self.message_action_focus(message_id, cx);
        let copied = self.transcript_ui.copied_message.as_deref() == Some(message_id);
        let focused = focus.contains_focused(window, cx);
        let always_visible = focused || copied || is_pinned;
        let copy_label = if copied {
            self.tr("已复制", "Copied")
        } else {
            self.tr("复制", "Copy")
        };
        let id = message_id.to_string();
        let copy_id = id.clone();
        let is_assistant = time_label.is_some();
        let feedback = self.transcript_ui.message_feedback.get(message_id).copied();
        let like_active = feedback == Some(MessageFeedback::Like);
        let dislike_active = feedback == Some(MessageFeedback::Dislike);
        let like_id = id.clone();
        let dislike_id = id.clone();
        let copy_clip_text = text.clone();
        let aloud_source_text = text.to_string();
        let like_label = self.tr("赞同", "Helpful");
        let dislike_label = self.tr("不满意", "Unhelpful");
        let edit_label = self.tr("编辑", "Edit");
        let mut row = div()
            .track_focus(&focus)
            .tab_stop(false)
            .mt(px(4.))
            .h_flex()
            .items_center()
            .gap(px(4.))
            .opacity(if always_visible { 1. } else { 0. })
            .when(
                !always_visible && !self.scroll_ui.transcript_scroll_hides_actions.get(),
                |row| {
                    row.group_hover(
                        SharedString::from(format!("message-hover-{message_id}")),
                        |s| s.opacity(1.),
                    )
                },
            )
            .child(
                Button::new(format!("copy-{message_id}"))
                    .ghost()
                    .w(px(24.))
                    .h(px(24.))
                    .p_0()
                    .rounded(px(6.))
                    .tooltip(copy_label)
                    .accessibility_label(copy_label)
                    .child(
                        Icon::new(if copied { Glyph::Check } else { Glyph::Copy })
                            .size(px(14.))
                            .text_color(if copied {
                                rgb(c.accent_green)
                            } else {
                                rgb(c.text_primary)
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            copy_clip_text.to_string(),
                        ));
                        this.transcript_ui.copied_message = Some(copy_id.clone());
                        this.arm_copy_reset(copy_id.clone(), cx);
                        this.notify_transcript(cx);
                    })),
            );

        if is_assistant {
            row = row
                .child(
                    Button::new(format!("like-{message_id}"))
                        .ghost()
                        .w(px(24.))
                        .h(px(24.))
                        .p_0()
                        .rounded(px(6.))
                        .tooltip(like_label)
                        .accessibility_label(like_label)
                        .child(Icon::new(Glyph::ThumbsUp).size(px(14.)).text_color(
                            if like_active {
                                rgb(c.accent_green)
                            } else {
                                rgba(c.foreground_subtle)
                            },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match this.transcript_ui.message_feedback.get(&like_id) {
                                Some(MessageFeedback::Like) => {
                                    this.transcript_ui.message_feedback.remove(&like_id);
                                }
                                _ => {
                                    this.transcript_ui
                                        .message_feedback
                                        .insert(like_id.clone(), MessageFeedback::Like);
                                }
                            }
                            this.notify_transcript(cx);
                        })),
                )
                .child(
                    Button::new(format!("dislike-{message_id}"))
                        .ghost()
                        .w(px(24.))
                        .h(px(24.))
                        .p_0()
                        .rounded(px(6.))
                        .tooltip(dislike_label)
                        .accessibility_label(dislike_label)
                        .child(Icon::new(Glyph::ThumbsDown).size(px(14.)).text_color(
                            if dislike_active {
                                rgb(c.workflow_active)
                            } else {
                                rgba(c.foreground_subtle)
                            },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match this.transcript_ui.message_feedback.get(&dislike_id) {
                                Some(MessageFeedback::Dislike) => {
                                    this.transcript_ui.message_feedback.remove(&dislike_id);
                                }
                                _ => {
                                    this.transcript_ui
                                        .message_feedback
                                        .insert(dislike_id.clone(), MessageFeedback::Dislike);
                                }
                            }
                            this.notify_transcript(cx);
                        })),
                );
            if let Some(label) = time_label {
                row = row.child(
                    div()
                        .text_size(self.ui_text(12.))
                        .text_color(rgba(c.foreground_subtlest))
                        .child(label),
                );
            }
            if has_table {
                let csv_src = text.clone();
                let export_csv_src = text.clone();
                let export_msg_id = id.clone();
                let tsv_src = text;
                row = row
                    .child(
                        Button::new(format!("copy-tbl-csv-{message_id}"))
                            .ghost()
                            .xsmall()
                            .tooltip(self.tr(
                                "复制首个 Markdown 表格为 CSV 到剪贴板",
                                "Copy Markdown table as CSV to clipboard",
                            ))
                            .child("CSV")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(csv_data) =
                                    extract_first_markdown_table_delimited(&csv_src, ',')
                                {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        csv_data,
                                    ));
                                    this.status_message = this
                                        .tr("已复制表格 (CSV)", "Copied Markdown table as CSV")
                                        .into();
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new(format!("copy-tbl-tsv-{message_id}"))
                            .ghost()
                            .xsmall()
                            .tooltip(self.tr(
                                "复制首个 Markdown 表格为 TSV（可直接粘贴至电子表格）",
                                "Copy Markdown table as TSV for spreadsheets",
                            ))
                            .child("TSV")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(tsv_data) =
                                    extract_first_markdown_table_delimited(&tsv_src, '\t')
                                {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        tsv_data,
                                    ));
                                    this.status_message = this
                                        .tr("已复制表格 (TSV)", "Copied Markdown table as TSV")
                                        .into();
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new(format!("export-tbl-csv-{message_id}"))
                            .ghost()
                            .xsmall()
                            .tooltip(self.tr(
                                "导出首个 Markdown 表格到工作区 .codex/exports/table-*.csv",
                                "Save Markdown table to workspace .codex/exports/table-*.csv",
                            ))
                            .child(".csv ↗")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let Some(csv_text) =
                                    cnx_runtime::office_region::markdown_table_to_csv(
                                        &export_csv_src,
                                    )
                                    .or_else(|| {
                                        extract_first_markdown_table_delimited(&export_csv_src, ',')
                                    })
                                else {
                                    let msg = this
                                        .tr(
                                            "未解析到可导出的 Markdown 表格",
                                            "No exportable Markdown table found",
                                        )
                                        .to_string();
                                    this.status_message = msg.clone();
                                    this.push_toast(
                                        crate::toast_stack::ToastKind::Error,
                                        this.tr("导出 CSV 失败", "CSV export failed").to_string(),
                                        Some(msg),
                                        cx,
                                    );
                                    cx.notify();
                                    return;
                                };
                                let out_dir =
                                    this.active_workspace_dir().join(".codex").join("exports");
                                let short_id: String = export_msg_id.chars().take(8).collect();
                                let out_path = out_dir.join(format!("table-{short_id}.csv"));
                                let write_res = std::fs::create_dir_all(&out_dir)
                                    .and_then(|_| std::fs::write(&out_path, csv_text));
                                match write_res {
                                    Ok(()) => {
                                        let notice = format!(
                                            "{}: {}",
                                            this.tr("已导出 CSV", "Exported CSV"),
                                            out_path.display()
                                        );
                                        this.status_message = notice.clone();
                                        this.push_toast(
                                            crate::toast_stack::ToastKind::Success,
                                            this.tr("已导出 CSV", "CSV exported").to_string(),
                                            Some(notice),
                                            cx,
                                        );
                                    }
                                    Err(err) => {
                                        let err_s = err.to_string();
                                        this.status_message = err_s.clone();
                                        this.push_toast(
                                            crate::toast_stack::ToastKind::Error,
                                            this.tr("导出 CSV 失败", "CSV export failed")
                                                .to_string(),
                                            Some(err_s),
                                            cx,
                                        );
                                    }
                                }
                                cx.notify();
                            })),
                    );
            }
            if let Some(prov) = self
                .session
                .messages
                .iter()
                .find(|m| m.id == message_id)
                .and_then(|m| m.provenance.as_ref())
                .filter(|p| p.total_items() > 0)
            {
                let badge = if self.language == Language::Chinese {
                    format!(
                        "溯源: {} 规则 · {} 技能 · {} 记忆",
                        prov.active_rules.len(),
                        prov.active_skills.len(),
                        prov.active_memories.len()
                    )
                } else {
                    format!(
                        "Provenance: {}R · {}S · {}M",
                        prov.active_rules.len(),
                        prov.active_skills.len(),
                        prov.active_memories.len()
                    )
                };
                row = row.child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.))
                        .bg(rgba(c.card_user_bg))
                        .text_size(px(10.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(badge),
                );
            }
            let regen_id = id.clone();
            let save_kb_id = id.clone();
            let save_kb_text = aloud_source_text.clone();
            let aloud_text = aloud_source_text;
            let aloud_lbl = if self.preferences.voice_muted {
                self.tr("朗读（已静音·按 F9 解除）", "Read Aloud (Muted · Press F9)")
            } else {
                self.tr("朗读此回复", "Read Aloud")
            };
            row = row
                .child(
                    Button::new(format!("save-kb-{message_id}"))
                        .ghost()
                        .xsmall()
                        .tooltip(self.tr(
                            "一键沉淀到当前项目参考资料库 (.codex/docs/) 并建立 @doc:<slug> 索引",
                            "Save reply into workspace Reference Docs (.codex/docs/) and index as @doc:<slug>",
                        ))
                        .child(self.tr("+ 资料库", "+ Docs"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.save_message_to_kb_action(&save_kb_id, save_kb_text.clone(), cx);
                        })),
                )
                .child(
                    Button::new(format!("read-aloud-{message_id}"))
                        .ghost()
                        .xsmall()
                        .tooltip(aloud_lbl)
                        .accessibility_label(aloud_lbl)
                        .child(self.tr("朗读", "Read"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.read_aloud_message_action(aloud_text.clone(), cx);
                        })),
                )
                .child(
                    Button::new(format!("regen-{message_id}"))
                        .ghost()
                        .w(px(24.))
                        .h(px(24.))
                        .p_0()
                        .rounded(px(6.))
                        .disabled(self.is_executing)
                        .tooltip(self.tr("重新生成此回复", "Regenerate response"))
                        .accessibility_label(self.tr("重新生成此回复", "Regenerate response"))
                        .child(
                            Icon::new(Glyph::RefreshCw)
                                .size(px(13.))
                                .text_color(rgba(c.foreground_subtle)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.regenerate_assistant_message(&regen_id, cx);
                        })),
                );
        } else {
            let edit_msg_id = id.clone();
            let fork_msg_id = id.clone();
            let rewind_msg_id = id.clone();
            let can_rewind = self
                .task_states
                .get(&self.session.id)
                .is_some_and(|s| s.can_rewind_turn(message_id));
            let busy = self.is_executing;
            row = row
                .child(
                    Button::new(format!("edit-{message_id}"))
                        .ghost()
                        .w(px(24.))
                        .h(px(24.))
                        .p_0()
                        .rounded(px(6.))
                        .disabled(busy)
                        .tooltip(self.tr("编辑并从此处重发", "Edit & resend from here"))
                        .accessibility_label(edit_label)
                        .child(
                            Icon::new(Glyph::Pencil)
                                .size(px(14.))
                                .text_color(rgba(c.foreground_subtle)),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_edit_user_message(&edit_msg_id, window, cx);
                        })),
                )
                .child(
                    Button::new(format!("fork-msg-{message_id}"))
                        .ghost()
                        .w(px(24.))
                        .h(px(24.))
                        .p_0()
                        .rounded(px(6.))
                        .disabled(busy)
                        .tooltip(self.tr("从此节点分叉新对话", "Fork thread from here"))
                        .accessibility_label(self.tr("从此节点分叉新对话", "Fork thread from here"))
                        .child(
                            Icon::new(Glyph::Blocks)
                                .size(px(13.))
                                .text_color(rgba(c.foreground_subtle)),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.fork_from_message(&fork_msg_id, window, cx);
                        })),
                )
                .when(can_rewind, |r| {
                    let rewind_chat_id = rewind_msg_id.clone();
                    r.child(
                        Button::new(format!("rewind-msg-{message_id}"))
                            .ghost()
                            .w(px(24.))
                            .h(px(24.))
                            .p_0()
                            .rounded(px(6.))
                            .disabled(busy)
                            .tooltip(self.tr("撤销本轮文件修改", "Rewind files from this turn"))
                            .accessibility_label(self.tr("撤销本轮文件修改", "Rewind files from this turn"))
                            .child(
                                Icon::new(Glyph::RefreshCw)
                                    .size(px(13.))
                                    .text_color(rgba(c.foreground_subtle)),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.rewind_turn_files(&rewind_msg_id, cx);
                            })),
                    )
                    .child(
                        Button::new(format!("rewind-chat-msg-{message_id}"))
                            .ghost()
                            .h(px(24.))
                            .px(px(6.))
                            .rounded(px(6.))
                            .disabled(busy)
                            .tooltip(self.tr(
                                "时间旅行：同步回滚后续代码并恢复到该轮对话输入（保留分叉快照）",
                                "Time-travel: rewind code & chat back to this turn (branch preserved)",
                            ))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("回溯", "Time-Travel")),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.rewind_code_and_chat_to_turn(&rewind_chat_id, window, cx);
                            })),
                    )
                });
        }

        row = row
            .when(is_pinned, |r| {
                r.child(
                    div()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(5.))
                        .bg(rgba(c.card_user_bg))
                        .h_flex()
                        .items_center()
                        .gap(px(3.))
                        .text_size(px(10.))
                        .text_color(rgb(c.link))
                        .child(crate::brand_icons::vector_micro_icon(
                            crate::brand_icons::VectorMicroGlyph::Bookmark,
                            10.,
                            c.link,
                        ))
                        .child(self.tr("已固定", "Pinned")),
                )
            })
            .child({
                let pin_id = id.clone();
                Button::new(format!("pin-{message_id}"))
                    .ghost()
                    .w(px(24.))
                    .h(px(24.))
                    .p_0()
                    .rounded(px(6.))
                    .selected(is_pinned)
                    .tooltip(if is_pinned {
                        self.tr("取消固定 (/compact 不再保留)", "Unpin from /compact")
                    } else {
                        self.tr("固定消息 (/compact 时原样保留)", "Pin across /compact")
                    })
                    .accessibility_label(if is_pinned {
                        self.tr("取消固定消息", "Unpin message")
                    } else {
                        self.tr("固定消息", "Pin message")
                    })
                    .child(crate::brand_icons::vector_micro_icon(
                        crate::brand_icons::VectorMicroGlyph::Bookmark,
                        12.,
                        if is_pinned {
                            c.link
                        } else {
                            c.muted_foreground
                        },
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_message_pin(&pin_id, cx);
                    }))
            });

        if let Some(pos) = self.session.messages.iter().position(|m| m.id == id) {
            if let Some((cur, total)) = self.session.branch_indicator(pos) {
                row = row.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(2.))
                        .px(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(c.card_border))
                        .child(
                            Button::new(format!("branch-prev-{message_id}"))
                                .ghost()
                                .w(px(18.))
                                .h(px(20.))
                                .p_0()
                                .disabled(self.is_executing)
                                .accessibility_label(self.tr("上一分支", "Previous branch"))
                                .child("<")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.switch_message_branch(pos, -1, cx);
                                })),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(format!("{cur}/{total}")),
                        )
                        .child(
                            Button::new(format!("branch-next-{message_id}"))
                                .ghost()
                                .w(px(18.))
                                .h(px(20.))
                                .p_0()
                                .disabled(self.is_executing)
                                .accessibility_label(self.tr("下一分支", "Next branch"))
                                .child(">")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.switch_message_branch(pos, 1, cx);
                                })),
                        ),
                );
            }
        }

        row
    }
}
