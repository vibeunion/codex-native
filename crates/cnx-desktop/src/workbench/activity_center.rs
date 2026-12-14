use super::*;
use cnx_runtime::ToolApprovalDecision;

impl PiDesktopApp {
    pub(crate) fn pending_activity_badge_count(&self) -> usize {
        let pending_approvals = self
            .active_runs
            .values()
            .filter(|r| r.pending_approval.is_some() || r.pending_question.is_some())
            .count();
        let unread_threads = self.unread_completed_sessions.len();
        let unread_inbox = self
            .auto_state
            .automation_inbox
            .iter()
            .filter(|i| !i.archived && i.unread)
            .count();
        pending_approvals + unread_threads + unread_inbox
    }

    pub(super) fn activity_center_view(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;

        let mut approval_session_ids: Vec<String> = self
            .active_runs
            .iter()
            .filter(|(_, run)| run.pending_approval.is_some() || run.pending_question.is_some())
            .map(|(sid, _)| sid.clone())
            .collect();
        approval_session_ids.sort();

        let mut unread_sids: Vec<String> = self.unread_completed_sessions.iter().cloned().collect();
        unread_sids.sort_by(|a, b| {
            let ua = self.session_ref(a).map(|s| s.updated_at).unwrap_or(0);
            let ub = self.session_ref(b).map(|s| s.updated_at).unwrap_or(0);
            ub.cmp(&ua)
        });

        let inbox_items: Vec<_> = self
            .auto_state
            .automation_inbox
            .iter()
            .filter(|i| !i.archived)
            .take(20)
            .cloned()
            .collect();
        let unread_inbox_count = inbox_items.iter().filter(|i| i.unread).count();

        let recent_events: Vec<_> = self
            .activity
            .activity_events
            .iter()
            .rev()
            .take(20)
            .cloned()
            .collect();

        let total_attention = approval_session_ids.len() + unread_sids.len() + unread_inbox_count;

        let section_header = |title: String, count: usize, accent: u32| {
            div()
                .h_flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(self.ui_text(13.))
                        .font_semibold()
                        .text_color(rgb(c.text_primary))
                        .child(title),
                )
                .when(count > 0, |row| {
                    row.child(
                        div()
                            .px(px(7.))
                            .py(px(1.))
                            .rounded_full()
                            .bg(rgba((accent << 8) | 0x24))
                            .text_size(px(11.))
                            .font_semibold()
                            .text_color(rgb(accent))
                            .child(count.to_string()),
                    )
                })
        };

        div()
            .id("activity-center-scroll")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .v_flex()
            .p_6()
            .gap_5()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .v_flex()
                            .gap(px(2.))
                            .child(heading(self.tr("待办与动态", "Activity")))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(self.tr(
                                        "跨项目汇总待审批命令、后台已完成未读会话与自动化收件箱结果。",
                                        "Cross-project inbox for pending approvals, unread completed threads, and automation results.",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .when(!unread_sids.is_empty() || unread_inbox_count > 0, |row| {
                                row.child(
                                    Button::new("activity-mark-all-read")
                                        .secondary()
                                        .small()
                                        .child(self.tr("全部标为已读", "Mark All Read"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.unread_completed_sessions.clear();
                                            this.activity.activity_unread = 0;
                                            this.mark_all_inbox_read(cx);
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("activity-back-to-chat")
                                    .ghost()
                                    .small()
                                    .icon(Glyph::X)
                                    .tooltip(self.tr("返回会话", "Back to thread"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sidebar.selected_nav = "chat";
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when(
                total_attention == 0 && inbox_items.is_empty() && recent_events.is_empty(),
                |view| {
                    view.child(
                        div()
                            .min_h(px(220.))
                            .rounded(px(14.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(
                                Icon::new(Glyph::Check)
                                    .size(px(22.))
                                    .text_color(rgb(c.accent_green)),
                            )
                            .child(
                                div()
                                    .text_size(self.ui_text(13.5))
                                    .font_medium()
                                    .child(self.tr("当前没有待处理的审批或未读结果", "All caught up — no pending approvals or unread runs")),
                            ),
                    )
                },
            )
            // 1. Pending Approvals & Questions
            .when(!approval_session_ids.is_empty(), |view| {
                view.child(
                    div()
                        .v_flex()
                        .gap_3()
                        .child(section_header(
                            self.tr("待审批请求", "Pending Approvals").into(),
                            approval_session_ids.len(),
                            c.workflow_active,
                        ))
                        .children(approval_session_ids.into_iter().filter_map(|sid| {
                            let run = self.active_runs.get(&sid)?;
                            let sess = self.session_ref(&sid);
                            let thread_title = sess
                                .map(|s| s.title.clone())
                                .filter(|t| !t.trim().is_empty())
                                .unwrap_or_else(|| self.tr("未命名会话", "Untitled thread").into());
                            let ws_path = self.session_workspace_dir(&sid);
                            let project_name = ws_path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or_else(|| self.tr("独立会话", "Standalone"))
                                .to_string();

                            if let Some(ref pending) = run.pending_approval {
                                let preview = approval_card::format_approval_preview(&pending.call);
                                let risk = cnx_runtime::assess_tool_approval_risk(
                                    &pending.call,
                                    &pending.approval_key,
                                );
                                let risk_label = if is_zh {
                                    risk.level.label_zh()
                                } else {
                                    risk.level.label_en()
                                };
                                let sid_once = sid.clone();
                                let sid_sess = sid.clone();
                                let sid_deny = sid.clone();
                                let sid_open = sid.clone();
                                Some(
                                    div()
                                        .p_4()
                                        .rounded(px(12.))
                                        .border_1()
                                        .border_color(rgb(c.workflow_active))
                                        .bg(rgb(c.card_bg))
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
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .px(px(6.))
                                                                .py(px(1.))
                                                                .rounded(px(6.))
                                                                .bg(rgba(c.card_user_bg))
                                                                .text_size(px(11.))
                                                                .text_color(rgba(c.foreground_subtle))
                                                                .child(project_name),
                                                        )
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .font_semibold()
                                                                .text_size(self.ui_text(13.))
                                                                .child(thread_title),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(6.))
                                                                .py(px(1.))
                                                                .rounded(px(6.))
                                                                .bg(rgba((c.workflow_active << 8) | 0x22))
                                                                .text_size(px(10.5))
                                                                .text_color(rgb(c.workflow_active))
                                                                .child(format!(
                                                                    "{} · {}",
                                                                    pending.call.name, risk_label
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .h_flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            Button::new(format!("act-allow-once-{sid}"))
                                                                .primary()
                                                                .xsmall()
                                                                .child(self.tr("允许一次", "Allow once"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.resolve_tool_approval(
                                                                            &sid_once,
                                                                            ToolApprovalDecision::AllowOnce,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Button::new(format!("act-allow-sess-{sid}"))
                                                                .secondary()
                                                                .xsmall()
                                                                .child(self.tr("本会话允许", "Allow session"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.resolve_tool_approval(
                                                                            &sid_sess,
                                                                            ToolApprovalDecision::AllowForSession,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Button::new(format!("act-deny-{sid}"))
                                                                .ghost()
                                                                .xsmall()
                                                                .child(self.tr("拒绝", "Deny"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.resolve_tool_approval(
                                                                            &sid_deny,
                                                                            ToolApprovalDecision::Deny {
                                                                                reason: None,
                                                                            },
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Button::new(format!("act-open-appr-{sid}"))
                                                                .ghost()
                                                                .xsmall()
                                                                .child(self.tr("打开线程", "Open"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.sidebar.selected_nav = "chat";
                                                                        this.activate_conversation(
                                                                            &sid_open, window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .px_3()
                                                .py_2()
                                                .rounded(px(8.))
                                                .bg(rgb(c.root_bg))
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_size(px(11.5))
                                                .text_color(rgb(c.text_primary))
                                                .truncate()
                                                .child(preview),
                                        )
                                        .when(!pending.reason.trim().is_empty(), |card| {
                                            card.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .child(pending.reason.clone()),
                                            )
                                        }),
                                )
                            } else if let Some(ref pq) = run.pending_question {
                                let sid_open = sid.clone();
                                let q_count = pq.questions.len();
                                Some(
                                    div()
                                        .p_4()
                                        .rounded(px(12.))
                                        .border_1()
                                        .border_color(rgb(c.link))
                                        .bg(rgb(c.card_bg))
                                        .h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_2()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(6.))
                                                        .bg(rgba(c.card_user_bg))
                                                        .text_size(px(11.))
                                                        .text_color(rgba(c.foreground_subtle))
                                                        .child(project_name),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .font_semibold()
                                                        .text_size(self.ui_text(13.))
                                                        .child(thread_title),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(rgb(c.link))
                                                        .child(if is_zh {
                                                            format!("等待回答 ({q_count} 个问题)")
                                                        } else {
                                                            format!("Awaiting input ({q_count} question(s))")
                                                        }),
                                                ),
                                        )
                                        .child(
                                            Button::new(format!("act-open-q-{sid}"))
                                                .primary()
                                                .xsmall()
                                                .child(self.tr("前往回答", "Answer in Thread"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.sidebar.selected_nav = "chat";
                                                    this.activate_conversation(
                                                        &sid_open, window, cx,
                                                    );
                                                })),
                                        ),
                                )
                            } else {
                                None
                            }
                        })),
                )
            })
            // 2. Unread Completed Background Threads
            .when(!unread_sids.is_empty(), |view| {
                view.child(
                    div()
                        .v_flex()
                        .gap_3()
                        .child(section_header(
                            self.tr("刚完成未读线程", "Unread Completed Threads").into(),
                            unread_sids.len(),
                            c.link,
                        ))
                        .children(unread_sids.into_iter().filter_map(|sid| {
                            let sess = self.session_ref(&sid)?;
                            let title = if sess.title.trim().is_empty() {
                                self.tr("未命名会话", "Untitled thread").to_string()
                            } else {
                                sess.title.clone()
                            };
                            let ws_path = self.session_workspace_dir(&sid);
                            let project_name = ws_path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or_else(|| self.tr("独立会话", "Standalone"))
                                .to_string();
                            let last_excerpt = sess
                                .messages
                                .iter()
                                .rev()
                                .find(|m| m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty())
                                .map(|m| {
                                    m.content
                                        .lines()
                                        .find(|l| !l.trim().is_empty())
                                        .unwrap_or("")
                                        .chars()
                                        .take(120)
                                        .collect::<String>()
                                })
                                .unwrap_or_default();
                            let open_sid = sid.clone();
                            let read_sid = sid.clone();
                            Some(
                                div()
                                    .p_3()
                                    .rounded(px(12.))
                                    .border_1()
                                    .border_color(rgb(c.link))
                                    .bg(rgb(c.card_bg))
                                    .v_flex()
                                    .gap(px(4.))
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
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .size(px(7.))
                                                            .rounded_full()
                                                            .bg(rgb(c.link)),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(6.))
                                                            .py(px(1.))
                                                            .rounded(px(6.))
                                                            .bg(rgba(c.card_user_bg))
                                                            .text_size(px(11.))
                                                            .text_color(rgba(c.foreground_subtle))
                                                            .child(project_name),
                                                    )
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .font_medium()
                                                            .text_size(self.ui_text(13.))
                                                            .child(title),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .h_flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        Button::new(format!("act-unread-open-{sid}"))
                                                            .primary()
                                                            .xsmall()
                                                            .child(self.tr("查看线程", "View"))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.sidebar.selected_nav = "chat";
                                                                    this.activate_conversation(
                                                                        &open_sid, window, cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new(format!("act-unread-dismiss-{sid}"))
                                                            .ghost()
                                                            .xsmall()
                                                            .child(self.tr("标为已读", "Mark read"))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.unread_completed_sessions
                                                                        .remove(&read_sid);
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .when(!last_excerpt.is_empty(), |card| {
                                        card.child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(rgba(c.foreground_subtle))
                                                .truncate()
                                                .child(last_excerpt),
                                        )
                                    }),
                            )
                        })),
                )
            })
            // 3. Automation Inbox & Recent Events
            .when(!inbox_items.is_empty() || !recent_events.is_empty(), |view| {
                view.child(
                    div()
                        .v_flex()
                        .gap_3()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(section_header(
                                    self.tr("自动化产出与系统动态", "Automation Inbox & Events")
                                        .into(),
                                    unread_inbox_count,
                                    c.accent_green,
                                ))
                                .when(!recent_events.is_empty(), |row| {
                                    row.child(
                                        Button::new("activity-clear-events")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("清空动态", "Clear Events"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.activity.activity_events.clear();
                                                this.activity.activity_unread = 0;
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                        .children(inbox_items.into_iter().map(|item| {
                            let open_id = item.id.clone();
                            let apply_id = item.id.clone();
                            let archive_id = item.id.clone();
                            let has_wt = item.worktree_path.is_some();
                            div()
                                .p_3()
                                .rounded(px(12.))
                                .border_1()
                                .border_color(if item.unread {
                                    rgb(c.link)
                                } else {
                                    rgba(c.card_border)
                                })
                                .bg(rgb(c.card_bg))
                                .v_flex()
                                .gap(px(4.))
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
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .font_medium()
                                                        .text_size(self.ui_text(13.))
                                                        .truncate()
                                                        .child(item.automation_name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(6.))
                                                        .bg(rgba(c.card_user_bg))
                                                        .text_size(px(11.))
                                                        .child(item.status.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap_1()
                                                .child(
                                                    Button::new(format!(
                                                        "act-inbox-open-{}",
                                                        item.id
                                                    ))
                                                    .secondary()
                                                    .xsmall()
                                                    .child(self.tr("查看线程", "Open"))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.open_inbox_item(
                                                                &open_id, window, cx,
                                                            );
                                                        },
                                                    )),
                                                )
                                                .when(has_wt, |r| {
                                                    r.child(
                                                        Button::new(format!(
                                                            "act-inbox-apply-{}",
                                                            item.id
                                                        ))
                                                        .ghost()
                                                        .xsmall()
                                                        .child(self.tr("应用变更", "Apply"))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.apply_inbox_worktree(
                                                                    &apply_id, cx,
                                                                );
                                                            },
                                                        )),
                                                    )
                                                })
                                                .child(
                                                    Button::new(format!(
                                                        "act-inbox-arch-{}",
                                                        item.id
                                                    ))
                                                    .ghost()
                                                    .xsmall()
                                                    .child(self.tr("归档", "Archive"))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.archive_inbox_item(
                                                                &archive_id, cx,
                                                            );
                                                        },
                                                    )),
                                                ),
                                        ),
                                )
                                .when(!item.summary.trim().is_empty(), |card| {
                                    card.child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgba(c.foreground_subtle))
                                            .truncate()
                                            .child(item.summary),
                                    )
                                })
                        }))
                        .children(recent_events.into_iter().map(|ev| {
                            let badge_color = match ev.kind {
                                crate::ActivityEventKind::Error => c.workflow_error,
                                crate::ActivityEventKind::Warning => c.workflow_active,
                                crate::ActivityEventKind::Success => c.accent_green,
                                crate::ActivityEventKind::Info => c.link,
                            };
                            let ev_sid = ev.session_id.clone();
                            div()
                                .px_3()
                                .py_2()
                                .rounded(px(10.))
                                .border_1()
                                .border_color(rgba(c.card_border))
                                .bg(rgb(c.card_bg))
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .size(px(7.))
                                                .rounded_full()
                                                .flex_shrink_0()
                                                .bg(rgb(badge_color)),
                                        )
                                        .child(
                                            div()
                                                .font_medium()
                                                .text_size(px(12.))
                                                .flex_shrink_0()
                                                .child(ev.title),
                                        )
                                        .when(!ev.detail.trim().is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(rgba(c.foreground_subtle))
                                                    .truncate()
                                                    .child(ev.detail),
                                            )
                                        }),
                                )
                                .when_some(ev_sid, |row, sid| {
                                    row.child(
                                        Button::new(format!("act-ev-open-{}", ev.id))
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("跳转", "Open"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.sidebar.selected_nav = "chat";
                                                this.activate_conversation(&sid, window, cx);
                                            })),
                                    )
                                })
                        })),
                )
            })
            .into_any_element()
    }
}
