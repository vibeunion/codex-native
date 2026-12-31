use super::*;
use cnx_runtime::ToolApprovalDecision;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ActivityDayBucket {
    Today,
    Yesterday,
    ThisWeek,
    Earlier,
}

impl ActivityDayBucket {
    pub(crate) const ALL: [Self; 4] = [Self::Today, Self::Yesterday, Self::ThisWeek, Self::Earlier];

    pub(crate) fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::Today => ("今天", "Today"),
            Self::Yesterday => ("昨天", "Yesterday"),
            Self::ThisWeek => ("最近 7 天", "This Week"),
            Self::Earlier => ("更早", "Earlier"),
        }
    }
}

pub(crate) fn normalize_epoch_ms(raw: i64) -> i64 {
    if raw > 0 && raw < 10_000_000_000 {
        raw.saturating_mul(1000)
    } else {
        raw
    }
}

pub(crate) fn classify_activity_day_bucket(item_ts: i64, now_raw: i64) -> ActivityDayBucket {
    const DAY_MS: i64 = 86_400_000;
    let now_ms = normalize_epoch_ms(now_raw);
    let ts_ms = normalize_epoch_ms(item_ts);
    if ts_ms <= 0 || now_ms <= 0 {
        return ActivityDayBucket::Earlier;
    }
    let now_day = now_ms.div_euclid(DAY_MS);
    let item_day = ts_ms.div_euclid(DAY_MS);
    let diff_days = (now_day - item_day).max(0);
    match diff_days {
        0 => ActivityDayBucket::Today,
        1 => ActivityDayBucket::Yesterday,
        2..=6 => ActivityDayBucket::ThisWeek,
        _ => ActivityDayBucket::Earlier,
    }
}

thread_local! {
    static TRIAGE_CACHE: std::cell::RefCell<
        Option<(u64, usize, Vec<cnx_app::triage_inbox::CrossProjectTriageItem>)>,
    > = const { std::cell::RefCell::new(None) };
}

fn invalidate_triage_cache() {
    TRIAGE_CACHE.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

fn triage_item_dismiss_key(item: &cnx_app::triage_inbox::CrossProjectTriageItem) -> String {
    format!(
        "{}::{}::{:?}",
        item.workspace_dir.display(),
        item.session_id,
        item.urgency
    )
}

impl PiDesktopApp {
    pub(crate) fn collect_active_triage_items(
        &self,
    ) -> Vec<cnx_app::triage_inbox::CrossProjectTriageItem> {
        let mut live_overlays = Vec::new();
        for (sid, run) in &self.active_runs {
            let awaiting = run.pending_approval.is_some() || run.pending_question.is_some();
            if awaiting {
                let ws_path = self.session_workspace_dir(sid);
                let title = self
                    .session_ref(sid)
                    .map(|s| s.title.clone())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| sid.clone());
                live_overlays.push(cnx_app::triage_inbox::LiveRunTriageOverlay {
                    workspace_dir: ws_path,
                    session_id: sid.clone(),
                    title,
                    awaiting_approval_or_question: true,
                    detail: run.status_message.clone(),
                    error: None,
                    updated_at_ms: normalize_epoch_ms(desktop_state::now() as i64),
                });
            }
        }
        let bucket = desktop_state::now() / 4;
        let active_ws = self.active_workspace_dir();
        let items = TRIAGE_CACHE.with(|slot| {
            let mut guard = slot.borrow_mut();
            if let Some((b, ov_len, cached)) = guard.as_ref() {
                if *b == bucket && *ov_len == live_overlays.len() {
                    return cached.clone();
                }
            }
            let loaded = cnx_app::triage_inbox::collect_cross_project_triage_inbox_in_root(
                &desktop_state::state_root(),
                std::slice::from_ref(&active_ws),
                &live_overlays,
                12,
            );
            *guard = Some((bucket, live_overlays.len(), loaded.clone()));
            loaded
        });
        let hide_scheduled = self.preferences.activity_hide_scheduled;
        items
            .into_iter()
            .filter(|item| {
                if hide_scheduled
                    && matches!(
                        item.urgency,
                        cnx_app::triage_inbox::TriageUrgency::AutomationDelivery
                    )
                {
                    return false;
                }
                !self
                    .overlay_ui
                    .dismissed_triage_keys
                    .contains(&triage_item_dismiss_key(item))
            })
            .collect()
    }

    pub(crate) fn pending_activity_badge_count(&self) -> usize {
        let approval_sids: HashSet<&String> = self
            .active_runs
            .iter()
            .filter(|(_, r)| r.pending_approval.is_some() || r.pending_question.is_some())
            .map(|(sid, _)| sid)
            .collect();
        let pending_approvals = approval_sids.len();
        let unread_inbox_sessions: HashSet<String> = if self.preferences.activity_hide_scheduled {
            HashSet::new()
        } else {
            self.auto_state
                .automation_inbox
                .iter()
                .filter(|i| !i.archived && i.unread)
                .map(|i| i.session_id.clone())
                .collect()
        };
        let unread_inbox = unread_inbox_sessions.len();
        let unread_threads = self
            .unread_completed_sessions
            .iter()
            .filter(|sid| !unread_inbox_sessions.contains(*sid))
            .count();
        let extra_triage = self
            .collect_active_triage_items()
            .into_iter()
            .filter(|item| {
                !approval_sids.contains(&item.session_id)
                    && !self.unread_completed_sessions.contains(&item.session_id)
                    && !unread_inbox_sessions.contains(&item.session_id)
            })
            .count();
        pending_approvals + unread_threads + unread_inbox + extra_triage
    }

    pub(super) fn activity_center_view(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_zh = self.language == Language::Chinese;
        let status_filter = self.activity.activity_status_filter;
        let hide_scheduled = self.preferences.activity_hide_scheduled;
        let now_ms = normalize_epoch_ms(desktop_state::now() as i64);

        let mut approval_session_ids: Vec<String> = self
            .active_runs
            .iter()
            .filter(|(_, run)| run.pending_approval.is_some() || run.pending_question.is_some())
            .map(|(sid, _)| sid.clone())
            .collect();
        approval_session_ids.sort();

        let mut running_session_ids: Vec<String> = self
            .active_runs
            .iter()
            .filter(|(_, run)| run.pending_approval.is_none() && run.pending_question.is_none())
            .map(|(sid, _)| sid.clone())
            .collect();
        running_session_ids.sort();

        let inbox_unread_sids: HashSet<String> = if hide_scheduled {
            HashSet::new()
        } else {
            self.auto_state
                .automation_inbox
                .iter()
                .filter(|i| !i.archived && i.unread)
                .map(|i| i.session_id.clone())
                .collect()
        };
        let mut unread_sids: Vec<String> = self
            .unread_completed_sessions
            .iter()
            .filter(|sid| !inbox_unread_sids.contains(*sid))
            .cloned()
            .collect();
        unread_sids.sort_by(|a, b| {
            let ua = self.session_ref(a).map(|s| s.updated_at).unwrap_or(0);
            let ub = self.session_ref(b).map(|s| s.updated_at).unwrap_or(0);
            ub.cmp(&ua)
        });

        let all_inbox_items: Vec<_> = if hide_scheduled {
            Vec::new()
        } else {
            self.auto_state
                .automation_inbox
                .iter()
                .filter(|i| !i.archived)
                .take(30)
                .cloned()
                .collect()
        };
        let unread_inbox_count = all_inbox_items.iter().filter(|i| i.unread).count();

        let all_recent_events: Vec<_> = self
            .activity
            .activity_events
            .iter()
            .rev()
            .take(30)
            .cloned()
            .collect();

        let failed_inbox_sids: HashSet<String> = all_inbox_items
            .iter()
            .filter(|i| {
                let st = i.status.to_ascii_lowercase();
                st.contains("fail") || st.contains("err")
            })
            .map(|i| i.session_id.clone())
            .collect();
        let all_triage_items = self.collect_active_triage_items();
        let extra_triage_approvals = all_triage_items
            .iter()
            .filter(|item| {
                matches!(
                    item.urgency,
                    cnx_app::triage_inbox::TriageUrgency::PendingDecision
                ) && !approval_session_ids.contains(&item.session_id)
            })
            .count();
        let extra_triage_unread = all_triage_items
            .iter()
            .filter(|item| {
                matches!(
                    item.urgency,
                    cnx_app::triage_inbox::TriageUrgency::ReadyToReview
                        | cnx_app::triage_inbox::TriageUrgency::AutomationDelivery
                ) && !unread_sids.contains(&item.session_id)
                    && !inbox_unread_sids.contains(&item.session_id)
            })
            .count();
        let extra_triage_failed = all_triage_items
            .iter()
            .filter(|item| {
                matches!(
                    item.urgency,
                    cnx_app::triage_inbox::TriageUrgency::FailedRun
                ) && !failed_inbox_sids.contains(&item.session_id)
            })
            .count();

        let total_approvals_count = approval_session_ids.len() + extra_triage_approvals;
        let total_running_count = running_session_ids.len();
        let total_unread_count = unread_sids.len() + unread_inbox_count + extra_triage_unread;
        let failed_count = failed_inbox_sids.len()
            + all_recent_events
                .iter()
                .filter(|e| matches!(e.kind, crate::ActivityEventKind::Error))
                .count()
            + extra_triage_failed;
        let total_all_count =
            total_approvals_count + total_running_count + total_unread_count + failed_count;

        let visible_triage_items: Vec<cnx_app::triage_inbox::CrossProjectTriageItem> =
            all_triage_items
                .into_iter()
                .filter(|item| match status_filter {
                    0 => true,
                    1 => matches!(
                        item.urgency,
                        cnx_app::triage_inbox::TriageUrgency::PendingDecision
                    ),
                    2 => false,
                    3 => matches!(
                        item.urgency,
                        cnx_app::triage_inbox::TriageUrgency::ReadyToReview
                            | cnx_app::triage_inbox::TriageUrgency::AutomationDelivery
                    ),
                    4 => matches!(
                        item.urgency,
                        cnx_app::triage_inbox::TriageUrgency::FailedRun
                    ),
                    _ => true,
                })
                .collect();

        // Apply status filter (0=All, 1=Needs Approval, 2=Running, 3=Unread, 4=Failed)
        let show_approvals = matches!(status_filter, 0 | 1);
        let show_running = matches!(status_filter, 0 | 2);
        let show_unread_threads = matches!(status_filter, 0 | 3);

        let inbox_items: Vec<_> = all_inbox_items
            .into_iter()
            .filter(|item| match status_filter {
                0 => true,
                3 => item.unread,
                4 => {
                    let st = item.status.to_ascii_lowercase();
                    st.contains("fail") || st.contains("err")
                }
                _ => false,
            })
            .collect();

        let recent_events: Vec<_> = all_recent_events
            .into_iter()
            .filter(|ev| match status_filter {
                0 => true,
                4 => matches!(ev.kind, crate::ActivityEventKind::Error),
                _ => false,
            })
            .collect();

        let visible_approvals = if show_approvals {
            approval_session_ids.len()
        } else {
            0
        };
        let visible_running = if show_running {
            running_session_ids.len()
        } else {
            0
        };
        let visible_unread = if show_unread_threads {
            unread_sids.len()
        } else {
            0
        };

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

        // Build chronological day-grouped timeline cards (`Today` / `Yesterday` / `This Week` / `Earlier`)
        let mut bucket_cards: [Vec<(i64, AnyElement)>; 4] =
            [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let bucket_index = |b: ActivityDayBucket| -> usize {
            match b {
                ActivityDayBucket::Today => 0,
                ActivityDayBucket::Yesterday => 1,
                ActivityDayBucket::ThisWeek => 2,
                ActivityDayBucket::Earlier => 3,
            }
        };

        if show_running {
            for sid in &running_session_ids {
                if let Some(run) = self.active_runs.get(sid) {
                    let sess = self.session_ref(sid);
                    let ts = sess
                        .map(|s| normalize_epoch_ms(s.updated_at))
                        .unwrap_or(now_ms);
                    let title = sess
                        .map(|s| s.title.clone())
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| self.tr("运行中线程", "Running thread").into());
                    let ws_path = self.session_workspace_dir(sid);
                    let project_name = ws_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_else(|| self.tr("独立会话", "Standalone"))
                        .to_string();
                    let open_sid = sid.clone();
                    let card = div()
                        .p_3()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgb(c.accent_green))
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
                                .child(div().size(px(7.)).rounded_full().bg(rgb(c.accent_green)))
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
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgba(c.foreground_subtle))
                                        .truncate()
                                        .child(run.status_message.clone()),
                                ),
                        )
                        .child(
                            Button::new(format!("act-run-open-{sid}"))
                                .secondary()
                                .xsmall()
                                .child(self.tr("进入线程", "Open"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.sidebar.selected_nav = "chat";
                                    this.activate_conversation(&open_sid, window, cx);
                                })),
                        )
                        .into_any_element();
                    let b = classify_activity_day_bucket(ts, now_ms);
                    bucket_cards[bucket_index(b)].push((ts, card));
                }
            }
        }

        if show_unread_threads {
            for sid in &unread_sids {
                if let Some(sess) = self.session_ref(sid) {
                    let ts = normalize_epoch_ms(sess.updated_at);
                    let title = if sess.title.trim().is_empty() {
                        self.tr("未命名会话", "Untitled thread").to_string()
                    } else {
                        sess.title.clone()
                    };
                    let ws_path = self.session_workspace_dir(sid);
                    let project_name = ws_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_else(|| self.tr("独立会话", "Standalone"))
                        .to_string();
                    let last_excerpt = sess
                        .messages
                        .iter()
                        .rev()
                        .find(|m| {
                            m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty()
                        })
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
                    let card = div()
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
                                        .child(div().size(px(7.)).rounded_full().bg(rgb(c.link)))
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
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.unread_completed_sessions
                                                        .remove(&read_sid);
                                                    cx.notify();
                                                })),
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
                        })
                        .into_any_element();
                    let b = classify_activity_day_bucket(ts, now_ms);
                    bucket_cards[bucket_index(b)].push((ts, card));
                }
            }
        }

        for item in &inbox_items {
            let ts = normalize_epoch_ms(item.created_at as i64);
            let open_id = item.id.clone();
            let apply_id = item.id.clone();
            let review_id = item.id.clone();
            let archive_id = item.id.clone();
            let has_wt = item.worktree_path.is_some();
            let confirm_apply =
                self.auto_state.inbox_apply_confirm.as_deref() == Some(item.id.as_str());
            let apply_target = item
                .base_branch
                .clone()
                .unwrap_or_else(|| self.tr("目标分支", "target branch").to_string());
            let summary = item.summary.clone();
            let card = div()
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
                                    Button::new(format!("act-inbox-open-{}", item.id))
                                        .secondary()
                                        .xsmall()
                                        .child(self.tr("查看线程", "Open"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_inbox_item(&open_id, window, cx);
                                        })),
                                )
                                .when(has_wt && !confirm_apply, |r| {
                                    r.child(
                                        Button::new(format!("act-inbox-review-apply-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("审查并应用", "Review & Apply"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.begin_inbox_apply_review(
                                                    &review_id, window, cx,
                                                );
                                            })),
                                    )
                                })
                                .when(has_wt && confirm_apply, |r| {
                                    r.child(
                                        Button::new(format!("act-inbox-apply-{}", item.id))
                                            .secondary()
                                            .xsmall()
                                            .child(format!(
                                                "{} {}",
                                                self.tr("确认应用到", "Confirm apply to"),
                                                apply_target
                                            ))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.apply_inbox_worktree(&apply_id, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("act-inbox-cancel-apply-{}", item.id))
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("取消", "Cancel"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.cancel_inbox_apply(cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new(format!("act-inbox-arch-{}", item.id))
                                        .ghost()
                                        .xsmall()
                                        .child(self.tr("归档", "Archive"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.archive_inbox_item(&archive_id, cx);
                                        })),
                                ),
                        ),
                )
                .when(!summary.trim().is_empty(), |card| {
                    card.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgba(c.foreground_subtle))
                            .truncate()
                            .child(summary),
                    )
                })
                .when(confirm_apply, |card| {
                    card.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(c.workflow_active))
                            .child(format!(
                                "{} {}",
                                self.tr(
                                    "请确认将工作树差异应用到",
                                    "Confirm applying worktree diff to"
                                ),
                                apply_target
                            )),
                    )
                })
                .into_any_element();
            let b = classify_activity_day_bucket(ts, now_ms);
            bucket_cards[bucket_index(b)].push((ts, card));
        }

        for ev in &recent_events {
            let ts = normalize_epoch_ms(ev.timestamp_ms);
            let badge_color = match ev.kind {
                crate::ActivityEventKind::Error => c.workflow_error,
                crate::ActivityEventKind::Warning => c.workflow_active,
                crate::ActivityEventKind::Success => c.accent_green,
                crate::ActivityEventKind::Info => c.link,
            };
            let ev_sid = ev.session_id.clone();
            let ev_detail = ev.detail.clone();
            let card = div()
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
                                .child(ev.title.clone()),
                        )
                        .when(!ev_detail.trim().is_empty(), |r| {
                            r.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .truncate()
                                    .child(ev_detail),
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
                .into_any_element();
            let b = classify_activity_day_bucket(ts, now_ms);
            bucket_cards[bucket_index(b)].push((ts, card));
        }

        for bucket in &mut bucket_cards {
            bucket.sort_by_key(|a| std::cmp::Reverse(a.0));
        }

        let total_timeline_items: usize = bucket_cards.iter().map(Vec::len).sum();
        let nothing_visible = visible_approvals == 0
            && visible_running == 0
            && visible_unread == 0
            && total_timeline_items == 0
            && visible_triage_items.is_empty();

        let filter_specs: [(u8, String); 5] = [
            (0, format!("{} ({total_all_count})", self.tr("全部", "All"))),
            (
                1,
                format!(
                    "{} ({total_approvals_count})",
                    self.tr("待审批", "Approvals")
                ),
            ),
            (
                2,
                format!("{} ({total_running_count})", self.tr("运行中", "Running")),
            ),
            (
                3,
                format!("{} ({total_unread_count})", self.tr("未读", "Unread")),
            ),
            (4, format!("{} ({failed_count})", self.tr("失败", "Failed"))),
        ];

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
                    .v_flex()
                    .gap_3()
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
                                                "按最新活跃日期分组汇总待审批命令、运行中线程、未读结果与自动化收件箱。",
                                                "Grouped by day of latest update across approvals, running threads, unread runs, and automations.",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_2()
                                    .when(!self.activity.activity_events.is_empty(), |row| {
                                        row.child(
                                            Button::new("activity-clear-events")
                                                .ghost()
                                                .small()
                                                .child(self.tr("清空动态", "Clear Events"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.activity.activity_events.clear();
                                                    this.activity.activity_unread = 0;
                                                    cx.notify();
                                                })),
                                        )
                                    })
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
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div().h_flex().flex_wrap().items_center().gap_1().children(
                                    filter_specs.into_iter().map(|(code, lbl)| {
                                        Button::new(SharedString::from(format!(
                                            "act-status-filter-{code}"
                                        )))
                                        .ghost()
                                        .xsmall()
                                        .flex_shrink_0()
                                        .selected(status_filter == code)
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.activity.activity_status_filter = code;
                                            cx.notify();
                                        }))
                                    }),
                                ),
                            )
                            .child(
                                Button::new("activity-toggle-hide-scheduled")
                                    .ghost()
                                    .xsmall()
                                    .selected(hide_scheduled)
                                    .child(if hide_scheduled {
                                        self.tr("已隐藏定时任务", "Scheduled Hidden")
                                    } else {
                                        self.tr("隐藏定时任务", "Hide Scheduled")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.preferences.activity_hide_scheduled =
                                            !this.preferences.activity_hide_scheduled;
                                        this.persist_active_session();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(self.render_activity_command_center_strip(c, cx))
            .when_some(
                self.render_cross_project_triage_deck(visible_triage_items, c, cx),
                |view, deck| view.child(deck),
            )
            .when(nothing_visible, |view| {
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
                                .child(self.tr(
                                    "当前筛选条件下没有待处理的审批或动态",
                                    "All caught up — no matching items in this filter",
                                )),
                        ),
                )
            })
            // 1. Urgent Pending Approvals & Questions
            .when(show_approvals && !approval_session_ids.is_empty(), |view| {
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
                                let preview =
                                    approval_card::format_approval_preview(&pending.call);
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
                                                                .text_color(rgba(
                                                                    c.foreground_subtle,
                                                                ))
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
                                                                .bg(rgba(
                                                                    (c.workflow_active << 8)
                                                                        | 0x22,
                                                                ))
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
                                                            Button::new(format!(
                                                                "act-allow-once-{sid}"
                                                            ))
                                                            .primary()
                                                            .xsmall()
                                                            .child(
                                                                self.tr("允许一次", "Allow once"),
                                                            )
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
                                                            Button::new(format!(
                                                                "act-allow-sess-{sid}"
                                                            ))
                                                            .secondary()
                                                            .xsmall()
                                                            .child(self.tr(
                                                                "本会话允许",
                                                                "Allow session",
                                                            ))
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
                                                            Button::new(format!(
                                                                "act-open-appr-{sid}"
                                                            ))
                                                            .ghost()
                                                            .xsmall()
                                                            .child(self.tr("打开线程", "Open"))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.sidebar.selected_nav =
                                                                        "chat";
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
                                                            format!(
                                                                "Awaiting input ({q_count} question(s))"
                                                            )
                                                        }),
                                                ),
                                        )
                                        .child(
                                            Button::new(format!("act-open-q-{sid}"))
                                                .primary()
                                                .xsmall()
                                                .child(self.tr("前往回答", "Answer in Thread"))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.sidebar.selected_nav = "chat";
                                                        this.activate_conversation(
                                                            &sid_open, window, cx,
                                                        );
                                                    },
                                                )),
                                        ),
                                )
                            } else {
                                None
                            }
                        })),
                )
            })
            // 2. Date-grouped Activity Timeline (`Today` / `Yesterday` / `This Week` / `Earlier`)
            .children(
                ActivityDayBucket::ALL
                    .into_iter()
                    .zip(bucket_cards)
                    .filter(|(_, items)| !items.is_empty())
                    .map(|(bucket, items)| {
                        let (zh, en) = bucket.label_zh_en();
                        let count = items.len();
                        div()
                            .v_flex()
                            .gap_2p5()
                            .child(section_header(
                                (if is_zh { zh } else { en }).into(),
                                count,
                                c.link,
                            ))
                            .children(items.into_iter().map(|(_, el)| el))
                    }),
            )
            .into_any_element()
    }

    fn dismiss_triage_item_record(
        &mut self,
        key: String,
        ws_dir: &std::path::Path,
        session_id: &str,
        is_failed: bool,
    ) {
        self.overlay_ui.dismissed_triage_keys.insert(key);
        if is_failed && ws_dir == self.active_workspace_dir() {
            if let Some(ts) = self.task_states.get_mut(session_id) {
                ts.error = None;
            }
            if let Some(sum) = self.session_summaries.get_mut(session_id) {
                sum.has_errors = false;
            }
            self.persist_active_session();
        }
        invalidate_triage_cache();
    }

    fn render_cross_project_triage_deck(
        &self,
        items: Vec<cnx_app::triage_inbox::CrossProjectTriageItem>,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if items.is_empty() {
            return None;
        }
        let is_zh = self.language == Language::Chinese;
        let clearable_records: Vec<(String, std::path::PathBuf, String, bool)> = items
            .iter()
            .filter(|item| {
                !matches!(
                    item.urgency,
                    cnx_app::triage_inbox::TriageUrgency::PendingDecision
                )
            })
            .map(|item| {
                (
                    triage_item_dismiss_key(item),
                    item.workspace_dir.clone(),
                    item.session_id.clone(),
                    matches!(
                        item.urgency,
                        cnx_app::triage_inbox::TriageUrgency::FailedRun
                    ),
                )
            })
            .collect();
        let has_clearable = !clearable_records.is_empty();
        Some(
            div()
                .id("cross-project-urgency-triage-deck")
                .p_4()
                .rounded(px(14.))
                .border_1()
                .border_color(rgba(c.card_border))
                .bg(rgb(c.card_bg))
                .v_flex()
                .gap_2()
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .v_flex()
                                .min_w_0()
                                .flex_1()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(self.ui_text(13.))
                                        .font_semibold()
                                        .text_color(rgb(c.text_primary))
                                        .child(self.tr("跨项目待处理队列", "Cross-Project Triage")),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(self.tr(
                                            "排序：待我决策 → 待审阅变更 → 执行异常 → 后台定时产出",
                                            "Order: Decision → Review → Failed → Scheduled",
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_2()
                                .when(has_clearable, |row| {
                                    row.child(
                                        Button::new("triage-clear-finished")
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("清除已结束项", "Clear Resolved"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                for (k, ws, sid, is_failed) in &clearable_records {
                                                    this.dismiss_triage_item_record(
                                                        k.clone(),
                                                        ws,
                                                        sid,
                                                        *is_failed,
                                                    );
                                                }
                                                cx.notify();
                                            })),
                                    )
                                })
                                .child(
                                    div()
                                        .px(px(7.))
                                        .py(px(1.))
                                        .rounded_full()
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(items.len().to_string()),
                                ),
                        ),
                )
                .children(items.into_iter().enumerate().map(|(idx, item)| {
                    let (zh_b, en_b) = item.urgency.label_zh_en();
                    let badge_txt = if is_zh { zh_b } else { en_b };
                    let accent = match item.urgency {
                        cnx_app::triage_inbox::TriageUrgency::PendingDecision => c.workflow_active,
                        cnx_app::triage_inbox::TriageUrgency::ReadyToReview => c.link,
                        cnx_app::triage_inbox::TriageUrgency::FailedRun => c.workflow_error,
                        cnx_app::triage_inbox::TriageUrgency::AutomationDelivery => c.accent_green,
                    };
                    let target_ws = item.workspace_dir.clone();
                    let target_sid = item.session_id.clone();
                    let dismiss_key = triage_item_dismiss_key(&item);
                    let dismiss_ws = item.workspace_dir.clone();
                    let dismiss_sid = item.session_id.clone();
                    let dismiss_is_failed = matches!(
                        item.urgency,
                        cnx_app::triage_inbox::TriageUrgency::FailedRun
                    );
                    let can_dismiss_row = !matches!(
                        item.urgency,
                        cnx_app::triage_inbox::TriageUrgency::PendingDecision
                    );
                    div()
                        .id(SharedString::from(format!("triage-row-{idx}")))
                        .px_3()
                        .py_2()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(rgba(c.card_border))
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
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(5.))
                                        .bg(rgba((accent << 8) | 0x20))
                                        .text_size(px(10.5))
                                        .font_medium()
                                        .text_color(rgb(accent))
                                        .child(badge_txt),
                                )
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(5.))
                                        .bg(rgba(c.card_user_bg))
                                        .text_size(px(11.))
                                        .text_color(rgba(c.foreground_subtle))
                                        .child(item.workspace_name),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_medium()
                                        .text_size(self.ui_text(12.5))
                                        .child(item.title),
                                )
                                .when(!item.detail.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .text_color(rgba(c.foreground_subtle))
                                            .child(cnx_app::triage_inbox::localize_triage_detail(
                                                &item.detail,
                                                self.language == Language::Chinese,
                                            )),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new(format!("triage-jump-{idx}"))
                                        .secondary()
                                        .xsmall()
                                        .child(self.tr("直达处理", "Jump"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.sidebar.selected_nav = "chat";
                                            if target_ws.is_dir() && target_ws != this.workspace_dir
                                            {
                                                this.select_project(
                                                    Some(target_ws.clone()),
                                                    window,
                                                    cx,
                                                );
                                            }
                                            if this.session_ref(&target_sid).is_some() {
                                                this.activate_conversation(&target_sid, window, cx);
                                            }
                                        })),
                                )
                                .when(can_dismiss_row, |row| {
                                    row.child(
                                        Button::new(format!("triage-dismiss-{idx}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(Glyph::X)
                                            .tooltip(self.tr("忽略此条记录", "Dismiss item"))
                                            .accessibility_label(
                                                self.tr("忽略此条记录", "Dismiss item"),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dismiss_triage_item_record(
                                                    dismiss_key.clone(),
                                                    &dismiss_ws,
                                                    &dismiss_sid,
                                                    dismiss_is_failed,
                                                );
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                }))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{classify_activity_day_bucket, ActivityDayBucket};

    #[test]
    fn classify_activity_day_bucket_groups_by_calendar_day() {
        let now_ms = 1_765_800_000_000_i64;
        assert_eq!(
            classify_activity_day_bucket(now_ms - 1_000, now_ms),
            ActivityDayBucket::Today
        );
        assert_eq!(
            classify_activity_day_bucket(now_ms - 86_400_000, now_ms),
            ActivityDayBucket::Yesterday
        );
        assert_eq!(
            classify_activity_day_bucket(now_ms - 3 * 86_400_000, now_ms),
            ActivityDayBucket::ThisWeek
        );
        assert_eq!(
            classify_activity_day_bucket(now_ms - 12 * 86_400_000, now_ms),
            ActivityDayBucket::Earlier
        );
    }
}
