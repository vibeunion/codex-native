use super::*;
#[path = "arena_scorecard.rs"]
mod arena_scorecard;

pub(super) fn awaiting_llm_first_token(
    is_executing: bool,
    messages: &[Message],
    has_pending_interaction: bool,
) -> bool {
    if !is_executing || has_pending_interaction {
        return false;
    }
    let Some(last) = messages
        .iter()
        .rev()
        .find(|m| m.role != cnx_runtime::Role::System)
    else {
        return false;
    };
    match last.role {
        cnx_runtime::Role::User | cnx_runtime::Role::Tool => true,
        cnx_runtime::Role::Assistant => {
            last.content.is_empty()
                && last.reasoning.as_deref().unwrap_or("").is_empty()
                && last.tool_calls.as_ref().is_none_or(Vec::is_empty)
                && last.tool_result.is_none()
        }
        cnx_runtime::Role::System => false,
    }
}

fn collapse_whitespace_prefix(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut out = String::with_capacity(text.len().min(max_chars * 4).min(256));
    let mut emitted = 0usize;
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            if emitted >= max_chars {
                break;
            }
            out.push(' ');
            emitted += 1;
            pending_space = false;
        }
        if emitted >= max_chars {
            break;
        }
        out.push(ch);
        emitted += 1;
    }
    out
}

impl PiDesktopApp {
    pub(crate) fn composer_content_width(&self, window: &Window) -> Pixels {
        let viewport_w = crate::window_geometry::effective_viewport_size(window).width;
        let narrow_pane = crate::ui_primitives::review_uses_single_column(viewport_w);
        let mut width = viewport_w;
        if sidebar_is_visible(self.sidebar.sidebar_visible, viewport_w) {
            width -=
                crate::ui_primitives::effective_sidebar_width_px(self.preferences.sidebar_width_px);
            if !self.settings_ui.show_settings {
                width -= px(crate::theme::WORKBENCH_STAGE_INSET_PX + 4.);
            }
        }
        if self.is_side_pane_docked_open(viewport_w) {
            width -= crate::ui_primitives::effective_right_panel_width(
                viewport_w,
                self.preferences.right_panel_width_px,
            ) + px(4.);
        }
        if self.aux_ui.side_chat_open {
            width -= crate::ui_primitives::SIDE_CHAT_DRAWER_WIDTH;
        }
        split_pane_content_width(width, self.aux_ui.split_session_id.is_some(), narrow_pane)
    }

    pub(crate) fn chat(
        &mut self,
        window: &mut Window,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content_width = self.composer_content_width(window);

        if self.sidebar.selected_nav == "history" {
            return self.render_deep_history_workbench(window, c, cx);
        }
        let empty = !self
            .session
            .messages
            .iter()
            .any(|message| message.role != cnx_runtime::Role::System);
        if empty && self.run_error.is_none() && !self.is_executing {
            self.arm_greeting_refresh(cx);
            let (hour, _, _, _) = local_clock();
            let (greeting_zh, greeting_en) = empty_greeting(hour);
            let greeting: SharedString = self.tr(greeting_zh, greeting_en).into();
            let mut font = window.text_style().font();
            font.weight = gpui::FontWeight::MEDIUM;
            let run = gpui::TextRun {
                len: greeting.len(),
                font,
                color: rgb(c.text_primary).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let natural_width = window
                .text_system()
                .shape_line(greeting.clone(), px(30.), &[run], None)
                .width;
            let available_width = (draft_greeting_width(content_width) - px(32.)).max(px(0.));
            let greeting_size =
                resolve_greeting_font_size(available_width / px(1.), natural_width / px(1.));
            let draft_scroll = window
                .use_keyed_state("empty-conversation-scroll", cx, |_, _| ScrollHandle::new())
                .read(cx)
                .clone();
            let vp = crate::window_geometry::effective_viewport_size(window);
            let leading_spacer_h = if vp.height < px(780.) {
                px(20.)
            } else {
                px(44.)
            };
            return div()
                .id("empty-conversation")
                .v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .children(self.goal_banner(c, cx))
                .child(
                    div()
                        .id("empty-conversation-scroll")
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .track_scroll(&draft_scroll)
                        .items_center()
                        .child(div().w_full().min_h(leading_spacer_h).flex_1())
                        .child(
                            draft_greeting_frame(content_width, vp.width).child(
                                draft_greeting_text(greeting_size.min(22.), c).child(greeting),
                            ),
                        )
                        .child(
                            draft_bottom_dock()
                                .children(self.pending_recovery_banner(content_width, c, cx))
                                .children(self.codex_engine_missing_notice(
                                    content_width,
                                    true,
                                    c,
                                    cx,
                                ))
                                .children(self.draft_onboard_banner(content_width, c, cx))
                                .child(div().mt_3().w_full().h_flex().justify_center().child(
                                    self.render_context_aware_empty_cards(
                                        content_width.min(px(672.)),
                                        cx,
                                    ),
                                )),
                        )
                        .child(div().w_full().min_h(px(16.)).flex_1()),
                )
                .child(
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .v_flex()
                        .items_center()
                        .pb(px(12.))
                        .child(
                            draft_bottom_dock()
                                .child(self.queue_view(content_width, c, cx))
                                .child(
                                    self.sub_views
                                        .composer_view
                                        .clone()
                                        .map(|v| v.into_any_element())
                                        .unwrap_or_else(|| {
                                            self.composer(content_width, c, window, cx)
                                        }),
                                ),
                        ),
                )
                .into_any_element();
        }
        if self.scroll_ui.scroll_pinned {
            self.overlay_ui.paused_follow_anchor_count = None;
        }
        let find_matches: std::sync::Arc<Vec<String>> = if self.aux_ui.thread_find_open {
            let query = self.aux_ui.thread_find_input.read(cx).value().to_string();
            let msg_count = self.session.messages.len();
            let last_msg_len = self
                .session
                .messages
                .last()
                .map(|m| {
                    m.content.len()
                        + m.reasoning.as_ref().map_or(0, String::len)
                        + m.tool_result.as_ref().map_or(0, |r| r.output.len())
                })
                .unwrap_or(0);
            let mut cache = self.caches.thread_find_cache.borrow_mut();
            if let Some((cq, csid, cmc, cml, cached)) = cache.as_ref() {
                if cq == &query
                    && csid == &self.session.id
                    && *cmc == msg_count
                    && *cml == last_msg_len
                {
                    cached.clone()
                } else {
                    let computed =
                        std::sync::Arc::new(self.thread_find_matching_ids_for_active(cx));
                    *cache = Some((
                        query,
                        self.session.id.clone(),
                        msg_count,
                        last_msg_len,
                        computed.clone(),
                    ));
                    computed
                }
            } else {
                let computed = std::sync::Arc::new(self.thread_find_matching_ids_for_active(cx));
                *cache = Some((
                    query,
                    self.session.id.clone(),
                    msg_count,
                    last_msg_len,
                    computed.clone(),
                ));
                computed
            }
        } else {
            std::sync::Arc::new(Vec::new())
        };
        let active_find_id = find_matches
            .get(
                self.aux_ui
                    .thread_find_cursor
                    .min(find_matches.len().saturating_sub(1)),
            )
            .cloned();
        let find_counter = if find_matches.is_empty() {
            "0/0".to_string()
        } else {
            let idx = self
                .aux_ui
                .thread_find_cursor
                .min(find_matches.len().saturating_sub(1))
                + 1;
            format!("{idx}/{}", find_matches.len())
        };
        div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .children(self.goal_banner(c, cx))
            .when_some(self.aux_ui.active_arena.as_ref(), |col, arena| {
                col.child(self.render_arena_scorecard_banner(arena, *c, cx))
            })
            .when_some(
                {
                    let ws = self.active_workspace_dir();
                    let report = self.cached_workspace_trust_report(&ws, cx);
                    (report.has_risks()
                        && !self
                            .preferences
                            .trusted_workspaces
                            .contains(&report.workspace_key)
                        && !self
                            .ws_index.dismissed_trust_workspaces
                            .contains(&report.workspace_key))
                    .then_some(report)
                },
                |col, report| {
                    let risk_list = report.risk_items.join(", ");
                    col.child(
                        div()
                            .w_full()
                            .px_3()
                            .py_2()
                            .border_b_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgba(c.card_user_bg))
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(self.ui_text(12.))
                                            .font_semibold()
                                            .text_color(rgb(c.text_primary))
                                            .child(self.tr(
                                                "工作区处于受限模式（未信任）",
                                                "Workspace is in Restricted Mode (Untrusted)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(self.ui_text(11.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(format!(
                                                "{}: {risk_list}",
                                                self.tr(
                                                    "检测到项目级可执行配置，已暂停自动 hooks/setup",
                                                    "Auto-hooks & setup scripts disabled for detected config",
                                                )
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("ws-trust-allow-btn")
                                            .primary()
                                            .xsmall()
                                            .child(self.tr("信任此工作区", "Trust Workspace"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.trust_active_workspace(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("ws-trust-dismiss-btn")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("保持受限", "Stay Restricted"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.dismiss_workspace_trust_banner(cx);
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .when(self.aux_ui.thread_find_open, |col| {
                col.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_1()
                        .border_b_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .max_w(px(340.))
                                .child(Input::new(&self.aux_ui.thread_find_input).h(px(28.))),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(find_counter),
                        )
                        .child(
                            icon_button(
                                "find-prev-btn",
                                self.tr("上一处", "Previous match"),
                                Glyph::ChevronUp,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.thread_find_step(-1, cx);
                            })),
                        )
                        .child(
                            icon_button(
                                "find-next-btn",
                                self.tr("下一处", "Next match"),
                                Glyph::ChevronDown,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.thread_find_step(1, cx);
                            })),
                        )
                        .child(
                            icon_button(
                                "find-close-btn",
                                self.tr("关闭查找", "Close find"),
                                Glyph::X,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_thread_find(cx);
                            })),
                        ),
                )
            })
            .when(self.aux_ui.thread_outline_open, |col| {
                let items: Arc<Vec<ThreadOutlineItem>> = {
                    use std::hash::{Hash, Hasher};
                    let msg_len = self.session.messages.len();
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    for msg in &self.session.messages {
                        if msg.role == cnx_runtime::Role::User {
                            msg.id.hash(&mut h);
                            msg.pinned.hash(&mut h);
                            msg.content.len().hash(&mut h);
                        }
                    }
                    let user_sig = h.finish();
                    let rewind_len = self
                        .task_states
                        .get(&self.session.id)
                        .map_or(0, |s| s.rewind_records.len());
                    let cached = {
                        let guard = self.caches.thread_outline_cache.borrow();
                        guard
                            .as_ref()
                            .filter(|(sid, mlen, usig, rlen, _)| {
                                sid == &self.session.id
                                    && *mlen == msg_len
                                    && *usig == user_sig
                                    && *rlen == rewind_len
                            })
                            .map(|(_, _, _, _, arc)| Arc::clone(arc))
                    };
                    if let Some(hit) = cached {
                        hit
                    } else {
                        let cp_ids: HashSet<String> = self
                            .task_states
                            .get(&self.session.id)
                            .map(|s| s.rewind_records.keys().cloned().collect())
                            .unwrap_or_default();
                        let arc = Arc::new(build_thread_outline_items(&self.session, &cp_ids));
                        *self.caches.thread_outline_cache.borrow_mut() = Some((
                            self.session.id.clone(),
                            msg_len,
                            user_sig,
                            rewind_len,
                            Arc::clone(&arc),
                        ));
                        arc
                    }
                };
                col.child(
                    div()
                        .id("thread-outline-panel")
                        .w_full()
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap(px(4.))
                        .when(items.is_empty(), |box_col| {
                            box_col.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr("暂无可导航回合", "No user turns in this thread yet")),
                            )
                        })
                        .children(items.iter().enumerate().map(|(oidx, item)| {
                            let target_id = item.message_id.clone();
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    Button::new(format!("outline-turn-{oidx}"))
                                        .ghost()
                                        .xsmall()
                                        .flex_1()
                                        .justify_start()
                                        .child(format!("#{} · {}", item.turn_number, item.preview))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.scroll_to_message_id(&target_id, cx);
                                        })),
                                )
                                .when(item.pinned, |row| {
                                    row.child(
                                        div()
                                            .px(px(4.))
                                            .rounded(px(4.))
                                            .bg(rgba(c.card_user_bg))
                                            .text_size(px(10.))
                                            .text_color(rgb(c.link))
                                            .child("Pin"),
                                    )
                                })
                                .when(item.has_checkpoint, |row| {
                                    row.child(
                                        div()
                                            .px(px(4.))
                                            .rounded(px(4.))
                                            .bg(rgba(c.card_user_bg))
                                            .text_size(px(10.))
                                            .text_color(rgb(c.accent_green))
                                            .child("CP"),
                                    )
                                })
                        })),
                )
            })
            .when(self.aux_ui.thread_notes_open, |col| {
                let note_val = self.aux_ui.thread_notes_input.read(cx).value().to_string();
                let note_chars = note_val.chars().count();
                let note_copy = note_val.clone();
                col.child(
                    div()
                        .id("thread-scratchpad-card")
                        .w_full()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_semibold()
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(if self.language == Language::Chinese {
                                            format!("线程便签（{note_chars} 字）")
                                        } else {
                                            format!("Thread Scratchpad ({note_chars} chars)")
                                        }),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(rgba(c.foreground_subtle))
                                                .child(self.tr(
                                                    "Enter 发送 · Shift+Enter 换行",
                                                    "Enter to send · Shift+Enter for newline",
                                                )),
                                        )
                                        .child(
                                            Button::new("notes-send-btn")
                                                .primary()
                                                .xsmall()
                                                .disabled(note_val.trim().is_empty())
                                                .child(
                                                    if self.is_session_executing(&self.session.id) {
                                                        self.tr("加入队列", "Queue")
                                                    } else {
                                                        self.tr("发送", "Send")
                                                    },
                                                )
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.send_thread_note_action(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("notes-insert-composer")
                                                .secondary()
                                                .xsmall()
                                                .disabled(note_val.trim().is_empty())
                                                .child(self.tr("插入输入框", "Insert to Prompt"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.insert_thread_note_into_composer_action(
                                                        window, cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new("notes-copy-btn")
                                                .ghost()
                                                .xsmall()
                                                .disabled(note_val.trim().is_empty())
                                                .child(self.tr("复制", "Copy"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            note_copy.clone(),
                                                        ),
                                                    );
                                                    this.status_message = this
                                                        .tr("已复制线程便签", "Copied scratchpad")
                                                        .into();
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("notes-clear-btn")
                                                .ghost()
                                                .xsmall()
                                                .disabled(note_val.trim().is_empty())
                                                .child(self.tr("清空", "Clear"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.clear_thread_note_action(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("notes-close-btn")
                                                .ghost()
                                                .xsmall()
                                                .child("×")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.toggle_thread_notes_action(window, cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(gpui_kit::component::input::Textarea::new(
                            &self.aux_ui.thread_notes_input,
                        )),
                )
            })
            .when(self.activity.activity_drawer_open, |col| {
                let events: Vec<ActivityEvent> = self
                    .activity.activity_events
                    .iter()
                    .filter(|ev| match self.activity.activity_filter {
                        1 => matches!(ev.kind, ActivityEventKind::Error | ActivityEventKind::Warning),
                        2 => ev.session_id.is_some(),
                        _ => true,
                    })
                    .take(24)
                    .cloned()
                    .collect();
                col.child(
                    div()
                        .id("activity-center-drawer")
                        .w_full()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_semibold()
                                                .child(self.tr("动态中心", "Activity Center")),
                                        )
                                        .children(
                                            [
                                                (0u8, self.tr("全部", "All")),
                                                (1u8, self.tr("报错/警告", "Errors")),
                                                (2u8, self.tr("关联线程", "Threads")),
                                            ]
                                            .into_iter()
                                            .map(|(f, lbl)| {
                                                Button::new(format!("act-flt-{f}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .selected(self.activity.activity_filter == f)
                                                    .child(lbl)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.activity.activity_filter = f;
                                                        cx.notify();
                                                    }))
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("act-diag-report-btn")
                                                .ghost()
                                                .xsmall()
                                                .tooltip(self.tr("复制脱敏本地环境诊断报告", "Copy redacted local environment diagnostic report"))
                                                .child(self.tr("诊断报告", "Bug Report"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.copy_local_diagnostic_report_action(
                                                        window, cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new("act-clear-btn")
                                                .ghost()
                                                .xsmall()
                                                .disabled(self.activity.activity_events.is_empty())
                                                .child(self.tr("清空", "Clear"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.clear_activity_events_action(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("act-close-btn")
                                                .ghost()
                                                .xsmall()
                                                .child("×")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_activity_drawer_action(cx);
                                                })),
                                        ),
                                ),
                        )
                        .when(events.is_empty(), |box_col| {
                            box_col.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgba(c.foreground_subtlest))
                                    .child(self.tr("暂无系统动态记录。", "No recent activity events.")),
                            )
                        })
                        .when(!events.is_empty(), |box_col| {
                            box_col.child(
                                div()
                                    .id("activity-events-scroll")
                                    .max_h(px(140.))
                                    .overflow_y_scroll()
                                    .v_flex()
                                    .gap(px(3.))
                                    .children(events.into_iter().map(|ev| {
                                        let kind_col = match ev.kind {
                                            ActivityEventKind::Error => rgb(c.workflow_error),
                                            ActivityEventKind::Warning => rgb(c.workflow_active),
                                            ActivityEventKind::Success => rgb(c.accent_green),
                                            ActivityEventKind::Info => rgb(c.link),
                                        };
                                        let jump_sid = ev.session_id.clone();
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .bg(rgba(c.card_user_bg))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(10.5))
                                                    .text_color(kind_col)
                                                    .child(format!("{} — {}", ev.title, ev.detail)),
                                            )
                                            .when_some(jump_sid, |r, sid| {
                                                r.child(
                                                    Button::new(format!("act-jump-{}", ev.id))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(self.tr("跳转", "Open"))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.activate_conversation(
                                                                    &sid, window, cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                            })
                                    })),
                            )
                        }),
                )
            })
            .when_some(self.aux_ui.pending_code_apply_preview.as_ref(), |col, (_, _, preview)| {
                col.child(
                    div()
                        .id("code-apply-preview-card")
                        .w_full()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .v_flex()
                        .gap(px(4.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_semibold()
                                        .child(format!(
                                            "{}: {} ({})",
                                            self.tr("写入前 Diff 确认", "Diff Before Apply"),
                                            preview.rel_path,
                                            if preview.is_new_file {
                                                format!("NEW +{}", preview.added_lines)
                                            } else {
                                                format!(
                                                    "+{} / -{}",
                                                    preview.added_lines, preview.removed_lines
                                                )
                                            }
                                        )),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap(px(4.))
                                        .child(
                                            Button::new("code-apply-cancel-btn")
                                                .ghost()
                                                .xsmall()
                                                .child(self.tr("取消", "Cancel"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.aux_ui.pending_code_apply_preview = None;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("code-apply-confirm-btn")
                                                .primary()
                                                .xsmall()
                                                .child(self.tr("确认写入", "Confirm Apply"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.confirm_code_block_apply_action(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("code-apply-diff-scroll")
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .p(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(c.root_bg))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(10.))
                                .child(preview.diff_excerpt.clone()),
                        ),
                )
            })
            .child({
                let pref_pins: &[String] = self
                    .preferences
                    .pinned_message_ids
                    .get(&self.session.id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let pin_set: Option<std::collections::HashSet<&str>> = (pref_pins.len() > 4)
                    .then(|| pref_pins.iter().map(String::as_str).collect());
                let mut pinned_pills: Vec<(String, String)> = Vec::new();
                for msg in &self.session.messages {
                    let is_pinned = msg.pinned
                        || pin_set.as_ref().map_or_else(
                            || pref_pins.iter().any(|id| id == &msg.id),
                            |set| set.contains(msg.id.as_str()),
                        );
                    if is_pinned {
                        let (_, clean_pin) = transcript_ux::split_steer_user_prefix(&msg.content);
                        let snippet = collapse_whitespace_prefix(clean_pin, 36);
                        let label = if snippet.is_empty() {
                            format!("#{}", msg.id.chars().take(6).collect::<String>())
                        } else {
                            snippet
                        };
                        pinned_pills.push((msg.id.clone(), label));
                        if pinned_pills.len() >= 8 {
                            break;
                        }
                    }
                }
                div().when(!pinned_pills.is_empty(), |wrap| {
                    wrap.w_full()
                        .px_3()
                        .py_1()
                        .border_b_1()
                        .border_color(rgba(c.card_border))
                        .bg(rgb(c.card_bg))
                        .h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(4.))
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(10.5))
                                .font_medium()
                                .text_color(rgba(c.foreground_subtle))
                                .child(crate::brand_icons::vector_micro_icon(
                                    crate::brand_icons::VectorMicroGlyph::Bookmark,
                                    11.,
                                    c.muted_foreground,
                                ))
                                .child(self.tr("书签:", "Pinned:")),
                        )
                        .children(pinned_pills.into_iter().take(8).map(|(mid, label)| {
                            let jump_id = mid.clone();
                            let unpin_id = mid.clone();
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(2.))
                                .rounded(px(999.))
                                .border_1()
                                .border_color(rgba(c.card_border))
                                .bg(rgba(c.card_user_bg))
                                .px(px(6.))
                                .py(px(1.))
                                .child(
                                    Button::new(format!("pin-jump-{mid}"))
                                        .ghost()
                                        .xsmall()
                                        .child(label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.scroll_to_message_id(&jump_id, cx);
                                        })),
                                )
                                .child(
                                    Button::new(format!("pin-rm-{mid}"))
                                        .ghost()
                                        .xsmall()
                                        .child("×")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_message_pin(&unpin_id, cx);
                                        })),
                                )
                        }))
                })
            })
            .child({
                let cached_window = self.get_or_build_transcript_window();
                let total_visible = cached_window.total_visible;
                let window_start = cached_window.window_start;
                let window_end = cached_window.window_end;
                let window_len = window_end.saturating_sub(window_start);
                let find_match_set: std::sync::Arc<std::collections::HashSet<String>> =
                    std::sync::Arc::new(find_matches.iter().cloned().collect());
                let show_top_banner = window_start > 0
                    || self.scroll_ui.transcript_visible_limit > DEFAULT_TRANSCRIPT_VISIBLE_LIMIT
                    || self.scroll_ui.transcript_window_anchor.is_some();
                let show_bottom_banner = window_end < total_visible;
                let show_collapse = self.scroll_ui.transcript_visible_limit > DEFAULT_TRANSCRIPT_VISIBLE_LIMIT
                    || self.scroll_ui.transcript_window_anchor.is_some();
                let total_rows =
                    window_len + usize::from(show_top_banner) + usize::from(show_bottom_banner);
                let session_hash = {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    self.session.id.hash(&mut hasher);
                    hasher.finish()
                };
                let (prev_sid_hash, prev_ws, _prev_we, prev_rows) = self.scroll_ui.transcript_list_sync.get();
                if prev_sid_hash != session_hash || prev_ws != window_start {
                    self.scroll_ui.transcript_list.reset(total_rows);
                    if self.scroll_ui.scroll_pinned {
                        self.scroll_ui.transcript_list.set_follow_mode(gpui::FollowMode::Tail);
                        self.scroll_ui.transcript_list.scroll_to_end();
                    }
                } else if prev_rows != total_rows {
                    if total_rows > prev_rows {
                        self.scroll_ui.transcript_list
                            .splice(prev_rows..prev_rows, total_rows - prev_rows);
                    } else {
                        self.scroll_ui.transcript_list.reset(total_rows);
                    }
                    if self.scroll_ui.scroll_pinned {
                        self.scroll_ui.transcript_list.set_follow_mode(gpui::FollowMode::Tail);
                        self.scroll_ui.transcript_list.scroll_to_end();
                    }
                }
                self.scroll_ui.transcript_list_sync
                    .set((session_hash, window_start, window_end, total_rows));

                let earlier_label: SharedString = match self.language {
                    Language::Chinese => format!("加载更早消息（还有 {window_start} 条）").into(),
                    Language::English => {
                        format!("Load earlier messages ({window_start} earlier)").into()
                    }
                };
                let collapse_label: SharedString =
                    self.tr("收起至最新 120 条", "Collapse to latest 120").into();
                let jump_label: SharedString = match self.language {
                    Language::Chinese => {
                        let later = total_visible.saturating_sub(window_end);
                        format!("跳回最新消息（下方还有 {later} 条）").into()
                    }
                    Language::English => {
                        let later = total_visible.saturating_sub(window_end);
                        format!("Jump to latest ({later} newer)").into()
                    }
                };
                let app_entity = cx.entity();
                let colors_copy = *c;
                let active_find_clone = active_find_id.clone();
                let top_offset = usize::from(show_top_banner);
                let cw_for_list = cached_window.clone();
                let conv_max_w = crate::ui_primitives::conversation_composer_width_with_max(
                    content_width,
                    self.preferences.max_conversation_width_px,
                );
                let list_el = gpui::list(self.scroll_ui.transcript_list.clone(), move |ix, window, cx| {
                    let app_row = app_entity.clone();
                    if show_top_banner && ix == 0 {
                        let app_earlier = app_row.clone();
                        let app_collapse = app_row.clone();
                        return div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(conv_max_w)
                                    .px(transcript_turn_padding(content_width))
                                    .pt(px(12.))
                                    .h_flex()
                                    .justify_center()
                                    .gap(px(8.))
                                    .when(window_start > 0, |row| {
                                        let lbl = earlier_label.clone();
                                        row.child(
                                            Button::new("transcript-load-earlier")
                                                .outline()
                                                .small()
                                                .rounded_full()
                                                .child(lbl)
                                                .on_click(move |_, _, cx| {
                                                    app_earlier.update(cx, |this, cx| {
                                                        this.scroll_ui.transcript_visible_limit = this
                                                            .scroll_ui.transcript_visible_limit
                                                            .saturating_add(TRANSCRIPT_PAGE_STEP);
                                                        this.notify_transcript(cx);
                                                    });
                                                }),
                                        )
                                    })
                                    .when(show_collapse, |row| {
                                        let lbl = collapse_label.clone();
                                        row.child(
                                            Button::new("transcript-collapse-latest")
                                                .ghost()
                                                .small()
                                                .rounded_full()
                                                .child(lbl)
                                                .on_click(move |_, _, cx| {
                                                    app_collapse.update(cx, |this, cx| {
                                                        this.scroll_ui.transcript_visible_limit =
                                                            DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
                                                        this.scroll_ui.transcript_window_anchor = None;
                                                        this.scroll_ui.scroll_pinned = true;
                                                        this.scroll_ui.transcript_list
                                                            .set_follow_mode(gpui::FollowMode::Tail);
                                                        this.scroll_ui.transcript_list.scroll_to_end();
                                                        this.notify_transcript(cx);
                                                    });
                                                }),
                                        )
                                    }),
                            )
                            .into_any_element();
                    }
                    let msg_index = ix - top_offset;
                    if show_bottom_banner && msg_index >= window_len {
                        let app_jump = app_row.clone();
                        let lbl = jump_label.clone();
                        return div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(conv_max_w)
                                    .px(transcript_turn_padding(content_width))
                                    .pt(px(12.))
                                    .h_flex()
                                    .justify_center()
                                    .child(
                                        Button::new("transcript-jump-latest")
                                            .outline()
                                            .small()
                                            .rounded_full()
                                            .child(lbl)
                                            .on_click(move |_, _, cx| {
                                                app_jump.update(cx, |this, cx| {
                                                    this.scroll_ui.transcript_window_anchor = None;
                                                    this.scroll_ui.transcript_visible_limit =
                                                        DEFAULT_TRANSCRIPT_VISIBLE_LIMIT;
                                                    this.scroll_ui.scroll_pinned = true;
                                                    this.scroll_ui.transcript_list
                                                        .set_follow_mode(gpui::FollowMode::Tail);
                                                    this.scroll_ui.transcript_list.scroll_to_end();
                                                    this.notify_transcript(cx);
                                                });
                                            }),
                                    ),
                            )
                            .into_any_element();
                    }
                    let global_index = window_start + msg_index;
                    let cw = &cw_for_list;
                    let fms = &find_match_set;
                    let af = active_find_clone.as_deref();
                    app_entity.update(cx, |this, cx| {
                        let Some(&raw_idx) = cw.visible_msg_indices.get(global_index) else {
                            return div().into_any_element();
                        };
                        let Some(message) = this.session.messages.get(raw_idx) else {
                            return div().into_any_element();
                        };
                        let continues_work = cw.continues_work.get(msg_index).copied().unwrap_or(false);
                        let is_find_hit = fms.contains(message.id.as_str());
                        let is_find_active = af == Some(message.id.as_str());
                        let summary_key = msg_index + (window_start - cw.summary_start);
                        let turn_summary = cw.file_summaries.get(&summary_key);
                        let has_workflows = this
                            .task_states
                            .get(&this.session.id)
                            .is_some_and(|st| {
                                st.workflows.iter().any(|w| w.parent_message_id == message.id)
                            });
                        let wg_entry = cw.work_groups.get(&msg_index);
                        let bucket_matches_expanded = |gkey: &str, mask: u8| -> bool {
                            [
                                work_group::WorkSubClusterKind::Explore,
                                work_group::WorkSubClusterKind::Changes,
                                work_group::WorkSubClusterKind::Terminal,
                                work_group::WorkSubClusterKind::Desktop,
                            ]
                            .into_iter()
                            .any(|kind| {
                                (mask & kind.bit()) != 0
                                    && this.transcript_ui.expanded_tools.contains(
                                        &work_group::work_group_bucket_key(gkey, kind),
                                    )
                            })
                        };
                        let (wg_full_expanded, wg_item_expanded) = match wg_entry {
                            Some(work_group::WorkGroupMembership::Head {
                                cluster,
                                bucket_mask,
                                ..
                            }) => {
                                let full = this
                                    .transcript_ui
                                    .expanded_tools
                                    .contains(&cluster.group_key)
                                    || this.aux_ui.tool_errors_only_filter
                                    || is_find_hit;
                                let item =
                                    full || bucket_matches_expanded(&cluster.group_key, *bucket_mask);
                                (full, item)
                            }
                            Some(work_group::WorkGroupMembership::Member {
                                group_key,
                                bucket_mask,
                                ..
                            }) => {
                                let full = this.transcript_ui.expanded_tools.contains(group_key)
                                    || this.aux_ui.tool_errors_only_filter
                                    || is_find_hit;
                                let item = full || bucket_matches_expanded(group_key, *bucket_mask);
                                (full, item)
                            }
                            None => (true, true),
                        };
                        if matches!(wg_entry, Some(work_group::WorkGroupMembership::Member { .. }))
                            && !wg_item_expanded
                            && !has_workflows
                            && turn_summary.is_none()
                        {
                            return div().into_any_element();
                        }
                        let show_msg_body = wg_item_expanded;
                        let is_user_turn_starter = message.role == cnx_runtime::Role::User
                            && !transcript_ux::is_system_guard_message(&message.content);
                        let mut row = div()
                            .w_full()
                            .max_w(conv_max_w)
                            .min_w_0()
                            .px(transcript_turn_padding(content_width))
                            .v_flex()
                            .items_stretch()
                            .gap(px(8.))
                            .pt(transcript_row_top(
                                global_index,
                                is_user_turn_starter,
                                continues_work,
                            ))
                            .when(is_find_hit && !is_find_active, |el| {
                                el.rounded(px(10.))
                                    .border_1()
                                    .border_color(rgba(colors_copy.card_border))
                            })
                            .when(is_find_active, |el| {
                                el.rounded(px(10.))
                                    .border_1()
                                    .border_color(rgb(colors_copy.link))
                                    .bg(rgba(colors_copy.selected))
                            });
                        if let Some(work_group::WorkGroupMembership::Head { cluster, .. }) =
                            wg_entry
                        {
                            row = row.child(this.work_group_summary_bar(
                                cluster,
                                wg_full_expanded,
                                &colors_copy,
                                window,
                                cx,
                            ));
                        }
                        if show_msg_body {
                            let is_final_assistant_reply = message.role
                                == cnx_runtime::Role::Assistant
                                && !message.content.trim().is_empty()
                                && message
                                    .tool_calls
                                    .as_ref()
                                    .is_none_or(|calls| calls.is_empty())
                                && message.tool_result.is_none()
                                && !this.is_session_executing(&this.session.id)
                                && !this
                                    .session
                                    .messages
                                    .iter()
                                    .skip(raw_idx + 1)
                                    .take_while(|m| m.role != cnx_runtime::Role::User)
                                    .any(|m| {
                                        m.role == cnx_runtime::Role::Assistant
                                            && !m.content.trim().is_empty()
                                    });
                            let msg_element = this.message(
                                message,
                                &cw.render_index,
                                content_width,
                                &colors_copy,
                                window,
                                cx,
                            );
                            if is_final_assistant_reply {
                                row = row.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .p(px(12.))
                                        .rounded(px(12.))
                                        .border_1()
                                        .border_color(rgba(colors_copy.dock_border_active))
                                        .bg(rgb(colors_copy.card_bg))
                                        .v_flex()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    Icon::new(Glyph::CircleCheck)
                                                        .size(px(14.))
                                                        .text_color(rgb(
                                                            colors_copy.accent_green,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(this.ui_text(12.))
                                                        .font_semibold()
                                                        .text_color(rgb(colors_copy.text_primary))
                                                        .child(this.tr(
                                                            "已完成 · 最终结果",
                                                            "Completed · Final result",
                                                        )),
                                                ),
                                        )
                                        .child(msg_element),
                                );
                            } else {
                                row = row.child(msg_element);
                            }
                            if message.role == cnx_runtime::Role::Assistant
                                && !message.content.is_empty()
                            {
                                if let Some(comment_cards) = this.render_assistant_code_comment_cards(
                                    &message.id,
                                    &message.content,
                                    &colors_copy,
                                    window,
                                    cx,
                                ) {
                                    row = row.child(comment_cards);
                                }
                            }
                        }
                        if let Some(state) = this.task_states.get(&this.session.id) {
                            for workflow in state
                                .workflows
                                .iter()
                                .filter(|w| w.parent_message_id == message.id)
                            {
                                row = row.child(this.workflow_card(workflow, &colors_copy, cx));
                            }
                        }
                        if let Some(summary) = turn_summary {
                            if let Some(deliverables) = this.render_turn_deliverable_cards(
                                &summary.turn_id,
                                &summary.changes,
                                &colors_copy,
                                cx,
                            ) {
                                row = row.child(deliverables);
                            }
                            row = row.child(this.file_summary_panel(
                                &summary.turn_id,
                                &summary.changes,
                                &colors_copy,
                                window,
                                cx,
                            ));
                        }
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(row)
                            .into_any_element()
                    })
                })
                .flex_1()
                .min_h_0()
                .size_full()
                .pb(px(20.));

                div()
                    .id("transcript")
                    .track_focus(&self.scroll_ui.transcript_focus)
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .v_flex()
                    .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, window, cx| {
                        let delta_y = event.delta.pixel_delta(window.line_height()).y / px(1.);
                        if delta_y > 0.5 && this.scroll_ui.scroll_pinned {
                            this.scroll_ui.scroll_pinned = false;
                            if this.overlay_ui.paused_follow_anchor_count.is_none() {
                                this.overlay_ui.paused_follow_anchor_count =
                                    Some(this.session.messages.len());
                            }
                            this.scroll_ui
                                .transcript_list
                                .set_follow_mode(gpui::FollowMode::Normal);
                            this.notify_transcript(cx);
                        }
                    }))
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                        let modifiers = event.keystroke.modifiers;
                        if !this.scroll_ui.transcript_focus.is_focused(window)
                            || modifiers.control
                            || modifiers.platform
                            || modifiers.alt
                        {
                            return;
                        }
                        let page = crate::window_geometry::effective_viewport_size(window).height * 0.75;
                        match (event.keystroke.key.as_str(), modifiers.shift) {
                            ("home", false) => {
                                this.scroll_ui.scroll_pinned = false;
                                this.scroll_ui.transcript_list.scroll_to(gpui::ListOffset {
                                    item_ix: 0,
                                    offset_in_item: px(0.),
                                });
                            }
                            ("end", false) => {
                                this.scroll_ui.scroll_pinned = true;
                                this.scroll_ui.transcript_list
                                    .set_follow_mode(gpui::FollowMode::Tail);
                                this.scroll_ui.transcript_list.scroll_to_end();
                            }
                            ("pageup", false) | ("space", true) => {
                                this.scroll_ui.scroll_pinned = false;
                                this.scroll_ui.transcript_list.scroll_by(-page);
                            }
                            ("pagedown", false) | ("space", false) => {
                                this.scroll_ui.scroll_pinned = false;
                                this.scroll_ui.transcript_list.scroll_by(page);
                            }
                            ("up", false) => {
                                this.scroll_ui.scroll_pinned = false;
                                this.scroll_ui.transcript_list.scroll_by(px(-40.));
                            }
                            ("down", false) => {
                                this.scroll_ui.scroll_pinned = false;
                                this.scroll_ui.transcript_list.scroll_by(px(40.));
                            }
                            _ => return,
                        }
                        cx.stop_propagation();
                        this.notify_transcript(cx);
                    }))
                    .child(list_el)
                    .when_some(self.pending_api_retry_status_strip(content_width, c, cx), |el, row| {
                        el.child(row)
                    })
                    .when_some(self.pending_llm_thinking_indicator(content_width, c, cx), |el, row| {
                        el.child(row)
                    })
                    .when_some(self.active_turn_progress_strip(content_width, c, cx), |el, row| {
                        el.child(row)
                    })
                    .when_some(self.pending_steer_strip(content_width, c, cx), |el, row| {
                        el.child(row)
                    })
            })
            .children(self.pending_recovery_banner(content_width, c, cx))
            .children(self.codex_engine_missing_notice(content_width, false, c, cx))
            .children(self.codex_import_notice(content_width, false, c, cx))
            .child(self.queue_view(content_width, c, cx))
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(
                        self.sub_views.composer_view
                            .clone()
                            .map(|v| v.into_any_element())
                            .unwrap_or_else(|| self.composer(content_width, c, window, cx)),
                    )
                    .when(
                        !self.scroll_ui.scroll_pinned && !self.session.messages.is_empty(),
                        |dock| {
                            let unread_steps = self
                                .overlay_ui
                                .paused_follow_anchor_count
                                .map(|anchor| self.session.messages.len().saturating_sub(anchor))
                                .unwrap_or(0);
                            let show_paused_pill = self.is_executing || unread_steps > 0;
                            let pill_label = if show_paused_pill {
                                if self.language == Language::Chinese {
                                    if unread_steps > 0 {
                                        format!("已暂停跟随 · 点击回到最新 (+{unread_steps})")
                                    } else {
                                        "已暂停跟随 · 点击回到最新".to_string()
                                    }
                                } else if unread_steps > 0 {
                                    format!("Auto-follow paused · Jump to latest (+{unread_steps})")
                                } else {
                                    "Auto-follow paused · Jump to latest".to_string()
                                }
                            } else {
                                self.tr("回到最新", "Scroll to bottom").to_string()
                            };
                            dock.child(
                                div()
                                    .absolute()
                                    .top(px(-40.))
                                    .left_0()
                                    .right_0()
                                    .h_flex()
                                    .justify_center()
                                    .child(
                                        Button::new("transcript-bottom")
                                            .outline()
                                            .small()
                                            .h(px(30.))
                                            .px(px(if show_paused_pill { 12. } else { 10. }))
                                            .rounded_full()
                                            .shadow_sm()
                                            .bg(rgb(c.card_bg))
                                            .accessibility_label(pill_label.clone())
                                            .tooltip(pill_label.clone())
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .text_size(self.ui_text(11.5))
                                                    .font_medium()
                                                    .child(Icon::new(Glyph::ArrowDown).size(px(13.5)))
                                                    .child(pill_label),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.scroll_ui.scroll_pinned = true;
                                                this.overlay_ui.paused_follow_anchor_count = None;
                                                this.scroll_ui
                                                    .transcript_list
                                                    .set_follow_mode(gpui::FollowMode::Tail);
                                                this.scroll_ui.transcript_list.scroll_to_end();
                                                this.notify_transcript(cx);
                                                cx.notify();
                                            })),
                                    ),
                            )
                        },
                    ),
            )
            .into_any_element()
    }
    pub(super) fn present_summary(
        &self,
        copy: ToolSummaryCopy,
        chevron_open: Option<bool>,
        emphasis: KindEmphasis,
    ) -> (ToolSummary, String) {
        let is_zh = self.language == Language::Chinese;
        let localized_detail =
            transcript_ux::localize_tool_summary_detail(&copy.kind, &copy.detail, is_zh);
        let kind = match copy.kind {
            ToolKindLabel::Localized(zh, en) => self.tr(zh, en).to_string(),
            ToolKindLabel::Raw(name) => name,
        };
        let status = copy
            .status
            .map(|(zh, en)| self.tr(zh, en).to_string())
            .unwrap_or_default();
        let label = summary_label(&kind, &localized_detail, &status);
        let summary = ToolSummary {
            id_key: SharedString::default(),
            icon: copy.icon,
            kind: kind.into(),
            detail: localized_detail.into(),
            status: status.into(),
            file_path: None,
            diff_counts: None,
            is_dark: false,
            reduced_motion: self.preferences.reduced_motion,
            text_size: self.ui_text(14.),
            chevron_open,
            chevron_opacity: if chevron_open.is_some() { 1. } else { 0. },
            chevron_radians: if chevron_open == Some(true) {
                std::f32::consts::FRAC_PI_2
            } else {
                0.
            },
            chevron_group: None,
            emphasis,
        };
        (summary, label)
    }
    /// Called for each user scroll tick of the transcript list. Action bars stop using hover
    /// reveal while scrolling (so buttons no longer flash as rows pass under the pointer) and
    /// re-enable it once scrolling has been idle for a moment.
    pub(crate) fn note_transcript_user_scroll(&mut self, cx: &mut Context<Self>) {
        if !self.scroll_ui.transcript_scroll_hides_actions.replace(true) {
            self.notify_transcript(cx);
        }
        if self.scroll_ui.transcript_scroll_idle_wake.replace(true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(280))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.scroll_ui.transcript_scroll_idle_wake.set(false);
                if this
                    .scroll_ui
                    .transcript_scroll_hides_actions
                    .replace(false)
                {
                    this.notify_transcript(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn track_message_hover(
        &self,
        id: String,
        row: Div,
        _cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let group_name = SharedString::from(format!("message-hover-{id}"));
        row.id(group_name.clone()).group(group_name)
    }

    pub(super) fn arm_copy_reset(&self, id: String, cx: &mut Context<Self>) {
        *self.scroll_ui.copy_reset.borrow_mut() = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.transcript_ui.copied_message.as_deref() == Some(id.as_str()) {
                    this.transcript_ui.copied_message = None;
                    this.notify_transcript(cx);
                }
            });
        }));
    }

    pub(super) fn arm_reasoning_roll_wake(
        &self,
        deadline: std::time::Instant,
        cx: &mut Context<Self>,
    ) {
        if self
            .scroll_ui
            .reasoning_roll_wake
            .borrow()
            .is_some_and(|current| current <= deadline)
        {
            return;
        }
        *self.scroll_ui.reasoning_roll_wake.borrow_mut() = Some(deadline);
        let delay = deadline.saturating_duration_since(std::time::Instant::now());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                let now = std::time::Instant::now();
                let next = {
                    let mut rolls = this.scroll_ui.reasoning_summary_rolls.borrow_mut();
                    let mut next: Option<std::time::Instant> = None;
                    for state in rolls.values_mut() {
                        settle_reasoning_roll(state, now);
                        if let Some(until) = state.hold_until.filter(|until| *until > now) {
                            next = Some(match next {
                                Some(current) => current.min(until),
                                None => until,
                            });
                        }
                    }
                    next
                };
                {
                    let mut armed = this.scroll_ui.reasoning_roll_wake.borrow_mut();
                    if *armed == Some(deadline) {
                        *armed = None;
                    }
                }
                if let Some(until) = next {
                    this.arm_reasoning_roll_wake(until, cx);
                }
                this.notify_transcript(cx);
            });
        })
        .detach();
    }

    pub(super) fn message_action_focus(
        &self,
        message_id: &str,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        self.scroll_ui
            .message_action_focus
            .borrow_mut()
            .entry(message_id.to_owned())
            .or_insert_with(|| cx.focus_handle().tab_stop(false))
            .clone()
    }

    pub(crate) fn cached_context_usage(
        &self,
        eff_model: &str,
    ) -> cnx_runtime::compact::ContextUsage {
        let msg_count = self.session.messages.len();
        let last_msg_len = self
            .session
            .messages
            .last()
            .map(|m| {
                m.content.len()
                    + m.reasoning.as_ref().map_or(0, String::len)
                    + m.tool_result.as_ref().map_or(0, |r| r.output.len())
            })
            .unwrap_or(0);
        let mut cache = self.caches.context_usage_cache.borrow_mut();
        if let Some((csid, cmc, cml, cmodel, usage)) = cache.as_ref() {
            if csid == &self.session.id
                && *cmc == msg_count
                && *cml == last_msg_len
                && cmodel == eff_model
            {
                return *usage;
            }
        }
        let computed =
            cnx_runtime::compact::estimate_context_usage(&self.session.messages, eff_model);
        *cache = Some((
            self.session.id.clone(),
            msg_count,
            last_msg_len,
            eff_model.to_string(),
            computed,
        ));
        computed
    }

    pub(super) fn get_or_build_transcript_window(&self) -> std::sync::Arc<CachedTranscriptWindow> {
        let msg_count = self.session.messages.len();
        let (last_msg_len, last_tool_len) = self
            .session
            .messages
            .last()
            .map(|m| {
                (
                    m.content.len()
                        + m.reasoning.as_ref().map_or(0, String::len)
                        + m.tool_result.as_ref().map_or(0, |r| r.output.len()),
                    m.tool_calls.as_ref().map_or(0, Vec::len),
                )
            })
            .unwrap_or((0, 0));
        let task_state = self.task_states.get(&self.session.id);
        let task_changes_len = task_state.map_or(0, |s| s.file_changes.len());
        let mut cache = self.caches.transcript_window_cache.borrow_mut();
        if let Some(cached) = cache.as_ref() {
            let total_est = cached.total_visible;
            let (ws, we) = compute_transcript_window(
                total_est,
                self.scroll_ui.transcript_visible_limit,
                self.scroll_ui.transcript_window_anchor,
            );
            if cached.session_id == self.session.id
                && cached.msg_count == msg_count
                && cached.last_msg_len == last_msg_len
                && cached.last_tool_len == last_tool_len
                && cached.task_changes_len == task_changes_len
                && cached.session_executing == self.is_executing
                && cached.window_start == ws
                && cached.window_end == we
            {
                return cached.clone();
            }
        }
        let built = std::sync::Arc::new(build_cached_transcript_window(
            &self.session,
            task_state,
            self.scroll_ui.transcript_visible_limit,
            self.scroll_ui.transcript_window_anchor,
            self.is_executing,
        ));
        *cache = Some(built.clone());
        built
    }
}

impl PiDesktopApp {
    fn pending_api_retry_status_strip(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let active_run = self.active_runs.get(&self.session.id)?;
        if active_run.stopped {
            return None;
        }
        let retry = active_run.active_retry.as_ref()?;
        let is_zh = self.language == Language::Chinese;
        let delay_str = if retry.delay_ms >= 1000 {
            format!("{:.1}s", retry.delay_ms as f32 / 1000.0)
        } else {
            format!("{}ms", retry.delay_ms)
        };
        let title = if is_zh {
            format!(
                "连接波动，正在自动重连（第 {}/{} 次 · 等待 {delay_str}）",
                retry.attempt, retry.max_retries
            )
        } else {
            format!(
                "Retrying model API ({}/{} · backoff {delay_str})",
                retry.attempt, retry.max_retries
            )
        };
        let reason_short =
            crate::workbench::run_notice::localize_retry_reason(&retry.reason, is_zh);
        Some(
            div()
                .id("chat-api-retry-status")
                .w_full()
                .flex_shrink_0()
                .flex()
                .justify_center()
                .pb(px(8.))
                .child(
                    div()
                        .w_full()
                        .max_w(crate::ui_primitives::conversation_composer_width_with_max(
                            content_width,
                            self.preferences.max_conversation_width_px,
                        ))
                        .min_w_0()
                        .px(transcript_turn_padding(content_width))
                        .child(
                            div()
                                .w_full()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgb(c.workflow_active))
                                .bg(rgb(c.card_bg))
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            Icon::new(Glyph::RefreshCw)
                                                .size(px(13.))
                                                .flex_shrink_0()
                                                .text_color(rgb(c.workflow_active)),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(self.ui_text(12.))
                                                .font_medium()
                                                .text_color(rgb(c.workflow_active))
                                                .child(title),
                                        )
                                        .when(!reason_short.trim().is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(self.ui_text(11.5))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(format!("— {reason_short}")),
                                            )
                                        }),
                                )
                                .child(
                                    Button::new("chat-api-retry-stop-btn")
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("停止", "Stop"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_run(cx);
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn pending_llm_thinking_indicator(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let active_run = self.active_runs.get(&self.session.id)?;
        if active_run.stopped {
            return None;
        }
        let has_pending_interaction =
            active_run.pending_approval.is_some() || active_run.pending_question.is_some();
        if !awaiting_llm_first_token(
            self.is_executing,
            &self.session.messages,
            has_pending_interaction,
        ) {
            return None;
        }
        self.arm_reasoning_roll_wake(
            std::time::Instant::now() + std::time::Duration::from_secs(1),
            cx,
        );
        let elapsed_ms = active_run.llm_step_started_at.elapsed().as_millis() as u64;
        let is_zh = self.language == Language::Chinese;
        let duration = format_reasoning_duration(Some(elapsed_ms), is_zh);
        let thought = self.tr("正在思考", "Thinking");
        let raw_status = active_run.status_message.trim();
        let stage_hint =
            if !raw_status.is_empty() && raw_status != "正在执行" && raw_status != "Working" {
                Some(raw_status.to_string())
            } else if elapsed_ms >= 3000 {
                Some(
                    self.tr("等待模型首包响应…", "Waiting for model stream…")
                        .to_string(),
                )
            } else {
                None
            };
        let muted = rgba(c.foreground_subtlest);
        let text_size = self.ui_text(14.);
        Some(
            div()
                .id("pending-llm-first-token-row")
                .w_full()
                .flex_shrink_0()
                .flex()
                .justify_center()
                .pb(px(12.))
                .child(
                    div()
                        .w_full()
                        .max_w(crate::ui_primitives::conversation_composer_width_with_max(
                            content_width,
                            self.preferences.max_conversation_width_px,
                        ))
                        .min_w_0()
                        .px(transcript_turn_padding(content_width))
                        .h_flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(text_size)
                        .child(
                            Icon::new(Glyph::Brain)
                                .size(px(16.))
                                .flex_shrink_0()
                                .text_color(gpui::Hsla::from(rgb(c.workflow_active))),
                        )
                        .child(if self.preferences.reduced_motion {
                            medium_label(thought.into(), gradient_text_strong(c))
                        } else {
                            sweeping_medium_label(
                                "pending-llm-thinking-sweep".into(),
                                thought.into(),
                                gradient_text_strong(c),
                            )
                        })
                        .child(div().flex_shrink_0().text_color(muted).child("·"))
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_color(muted)
                                .child(duration),
                        )
                        .when_some(stage_hint, |row, hint| {
                            row.child(div().flex_shrink_0().text_color(muted).child("·"))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(self.ui_text(12.5))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(hint),
                                )
                        }),
                )
                .into_any_element(),
        )
    }

    /// Compact progress row shown while a turn is still active after streaming
    /// has started (or between tool steps). It tells the user that whatever is
    /// on screen is interim output, not the final answer yet.
    fn active_turn_progress_strip(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let active_run = self.active_runs.get(&self.session.id)?;
        if active_run.stopped || !self.is_executing {
            return None;
        }
        let has_pending_interaction =
            active_run.pending_approval.is_some() || active_run.pending_question.is_some();
        if has_pending_interaction {
            return None;
        }
        let awaiting_first =
            awaiting_llm_first_token(self.is_executing, &self.session.messages, false);
        if awaiting_first {
            // The "Thinking" indicator above already covers this phase.
            return None;
        }
        if self
            .session
            .messages
            .iter()
            .all(|m| m.role == cnx_runtime::Role::User)
        {
            return None;
        }
        self.arm_reasoning_roll_wake(
            std::time::Instant::now() + std::time::Duration::from_secs(1),
            cx,
        );
        let elapsed_ms = active_run.started_at.elapsed().as_millis() as u64;
        let is_zh = self.language == Language::Chinese;
        let duration = format_reasoning_duration(Some(elapsed_ms), is_zh);
        let label = if is_zh {
            format!("本轮仍在执行 · 已用时 {duration} · 上方内容为阶段性输出，最终结果尚未完成")
        } else {
            format!(
                "Turn still running · {duration} elapsed · output above is interim; the final result is not ready yet"
            )
        };
        Some(
            div()
                .id("active-turn-progress-row")
                .w_full()
                .flex_shrink_0()
                .flex()
                .justify_center()
                .pb(px(8.))
                .child(
                    div()
                        .w_full()
                        .max_w(crate::ui_primitives::conversation_composer_width_with_max(
                            content_width,
                            self.preferences.max_conversation_width_px,
                        ))
                        .min_w_0()
                        .px(transcript_turn_padding(content_width))
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtlest))
                                .child(label),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Shows steer instructions that were sent but not yet injected into the
    /// running loop, so clicking "Steer" never looks like a no-op.
    fn pending_steer_strip(
        &self,
        content_width: Pixels,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let _ = cx;
        let active_run = self.active_runs.get(&self.session.id)?;
        let queued: Vec<String> = active_run
            .steer_queue
            .lock()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default();
        if queued.is_empty() {
            return None;
        }
        let is_zh = self.language == Language::Chinese;
        let first = queued.first().map(|s| s.trim()).unwrap_or("");
        let preview: String = first.chars().take(48).collect();
        let escaped_preview = preview.replace('\n', " ");
        let more = if queued.len() > 1 {
            if is_zh {
                format!(" 等 {} 条", queued.len())
            } else {
                format!(" (+{})", queued.len() - 1)
            }
        } else {
            String::new()
        };
        let label = if is_zh {
            format!("已排队纠偏：{escaped_preview}{more}（将在当前步骤完成后注入）")
        } else {
            format!("Steer queued: \"{escaped_preview}\"{more} (injected after the current step)")
        };
        Some(
            div()
                .id("pending-steer-row")
                .w_full()
                .flex_shrink_0()
                .flex()
                .justify_center()
                .pb(px(8.))
                .child(
                    div()
                        .w_full()
                        .max_w(crate::ui_primitives::conversation_composer_width_with_max(
                            content_width,
                            self.preferences.max_conversation_width_px,
                        ))
                        .min_w_0()
                        .px(transcript_turn_padding(content_width))
                        .child(
                            div()
                                .w_full()
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgba(c.card_border))
                                .bg(rgba(c.card_user_bg))
                                .px(px(10.))
                                .py(px(6.))
                                .text_size(self.ui_text(12.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(Icon::new(Glyph::ArrowUp).size(px(12.)).flex_shrink_0())
                                .child(label),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{awaiting_llm_first_token, collapse_whitespace_prefix};
    use cnx_runtime::Message;

    #[test]
    fn awaiting_llm_first_token_detects_pre_delta_and_post_tool_waits() {
        assert!(!awaiting_llm_first_token(
            false,
            &[Message::user("hi")],
            false
        ));
        assert!(!awaiting_llm_first_token(
            true,
            &[Message::user("hi")],
            true
        ));
        assert!(awaiting_llm_first_token(
            true,
            &[Message::user("hi")],
            false
        ));

        let tool_done = Message::tool_result("tc1", "bash", "ok", false);
        assert!(awaiting_llm_first_token(
            true,
            &[Message::user("hi"), tool_done],
            false
        ));

        let mut thinking_started = Message::assistant("");
        thinking_started.reasoning = Some("step 1".into());
        assert!(!awaiting_llm_first_token(
            true,
            &[Message::user("hi"), thinking_started],
            false
        ));

        let text_started = Message::assistant("Hello");
        assert!(!awaiting_llm_first_token(
            true,
            &[Message::user("hi"), text_started],
            false
        ));
    }

    #[test]
    fn collapse_whitespace_prefix_handles_unicode_and_early_stop() {
        assert_eq!(
            collapse_whitespace_prefix("   hello\n\t world  ", 36),
            "hello world"
        );
        assert_eq!(collapse_whitespace_prefix("   \t\n  ", 36), "");
        assert_eq!(collapse_whitespace_prefix("a  b", 3), "a b");
        assert_eq!(collapse_whitespace_prefix("a   b", 2), "a ");
        assert_eq!(
            collapse_whitespace_prefix("中文   测试  段落", 6),
            "中文 测试 "
        );
        let long = format!("prefix {}", "x".repeat(100_000));
        assert_eq!(collapse_whitespace_prefix(&long, 10).chars().count(), 10);
    }
}
