use super::*;
use cnx_app::task_state::GoalVerificationStatus;

impl PiDesktopApp {
    pub(super) fn render_living_goal_contract_card(
        &self,
        c: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.task_states.get(&self.session.id)?;
        let goal = state.goal.as_ref()?;
        let is_paused = goal.is_paused();
        let is_completed = goal.is_completed();
        if goal.started_at_ms > 0 && !is_paused && !is_completed {
            self.arm_reasoning_roll_wake(
                std::time::Instant::now() + std::time::Duration::from_secs(1),
                cx,
            );
        }
        let elapsed_label = goal.format_elapsed_now();
        let status_display = match goal.status.as_str() {
            "paused" => self.tr("已暂停", "Paused"),
            "completed" => self.tr("已完成", "Completed"),
            "needs_continuation" => self.tr("需要继续", "Needs continuation"),
            "failed" => self.tr("异常暂停", "Failed"),
            _ => self.tr("推进中", "Running"),
        };
        let status_fg = if is_completed {
            rgb(c.accent_green)
        } else if is_paused {
            rgba(c.foreground_subtle)
        } else if goal.status == "failed" {
            rgb(c.workflow_error)
        } else {
            rgb(c.workflow_active)
        };

        let total_ms = goal.milestones.len();
        let done_ms = goal.completed_milestones_count();
        let verify_cmd = goal.verification_command.clone();
        let verify_status = goal.verification_status;
        let verify_failed_excerpt = (verify_status == GoalVerificationStatus::Failed)
            .then(|| {
                goal.last_verification_output
                    .as_deref()
                    .unwrap_or("")
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("")
                    .chars()
                    .take(140)
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty());

        Some(
            div()
                .id("conversation-goal-banner")
                .w_full()
                .v_flex()
                .gap(px(6.))
                .px_3()
                .py(px(7.))
                .border_b_1()
                .border_color(rgba(c.dock_border))
                .bg(rgb(c.card_bg))
                .text_size(self.ui_text(12.))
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
                                .bg(rgba(c.card_user_bg))
                                .text_size(px(11.))
                                .font_medium()
                                .text_color(status_fg)
                                .child(self.tr("目标契约", "Goal Spec")),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .font_medium()
                                .text_color(rgb(c.text_primary))
                                .child(goal.objective.clone()),
                        )
                        .when(total_ms > 0, |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .rounded(px(4.))
                                    .bg(rgba(c.card_user_bg))
                                    .px(px(6.))
                                    .py(px(2.))
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!("{done_ms}/{total_ms}")),
                            )
                        })
                        .child(
                            div()
                                .id("goal-elapsed-pill")
                                .flex_shrink_0()
                                .rounded(px(4.))
                                .bg(rgba(c.card_user_bg))
                                .px(px(6.))
                                .py(px(2.))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_size(px(11.))
                                .text_color(status_fg)
                                .child(format!("⏱ {elapsed_label}")),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(rgba(c.dock_border))
                                .px(px(6.))
                                .py(px(2.))
                                .text_color(rgba(c.foreground_subtle))
                                .child(format!("{status_display} · #{}", goal.iteration)),
                        )
                        .when_some(verify_cmd, |row, cmd| {
                            let (v_lbl, v_fg) = match verify_status {
                                GoalVerificationStatus::Pending => (
                                    format!("{} `{cmd}`", self.tr("验收门禁", "Verify")),
                                    rgba(c.foreground_subtle),
                                ),
                                GoalVerificationStatus::Running => (
                                    format!("{} `{cmd}`…", self.tr("验收中", "Verifying")),
                                    rgb(c.workflow_active).into(),
                                ),
                                GoalVerificationStatus::Passed => (
                                    format!("✓ `{cmd}`"),
                                    rgb(c.accent_green).into(),
                                ),
                                GoalVerificationStatus::Failed => (
                                    format!("✗ `{cmd}`"),
                                    rgb(c.workflow_error).into(),
                                ),
                            };
                            row.child(
                                Button::new("goal-run-verify-gate")
                                    .ghost()
                                    .xsmall()
                                    .disabled(verify_status == GoalVerificationStatus::Running)
                                    .tooltip(self.tr(
                                        "立即在当前工作区执行目标验收门禁命令",
                                        "Run the goal verification gate command in active workspace",
                                    ))
                                    .child(div().text_size(px(11.)).text_color(v_fg).child(v_lbl))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_active_goal_verification_gate(cx);
                                    })),
                            )
                        })
                        .when(verify_status == GoalVerificationStatus::Failed, |row| {
                            row.child(
                                Button::new("goal-auto-repair-btn")
                                    .primary()
                                    .xsmall()
                                    .child(self.tr("一键回喂修复", "Auto-Repair"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_goal_auto_repair(cx);
                                    })),
                            )
                        })
                        .when(!is_completed, |bar| {
                            bar.child(
                                Button::new("goal-manual-complete")
                                    .ghost()
                                    .xsmall()
                                    .tooltip(self.tr(
                                        "由用户确认目标已验收完成",
                                        "Mark goal accepted and completed by user",
                                    ))
                                    .child(self.tr("✓ 标记完成", "✓ Mark done"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let sid = this.session.id.clone();
                                        if let Some(state) = this.task_states.get_mut(&sid) {
                                            let _ = state.complete_goal();
                                            state.queue_paused = false;
                                        }
                                        this.aux_ui.persistent_goal_sessions.remove(&sid);
                                        this.persist_active_session();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("goal-pause-resume")
                                    .ghost()
                                    .xsmall()
                                    .selected(is_paused)
                                    .child(if is_paused {
                                        self.tr("▶ 继续推进", "▶ Resume")
                                    } else {
                                        self.tr("⏸ 暂停", "⏸ Pause")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_active_goal_paused(cx);
                                    })),
                            )
                        })
                        .child(
                            icon_button("goal-clear", self.tr("清除目标", "Clear goal"), Glyph::X)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let sid = this.session.id.clone();
                                    this.aux_ui.persistent_goal_sessions.remove(&sid);
                                    if let Some(state) = this.task_states.get_mut(&sid) {
                                        state.goal = None;
                                    }
                                    this.persist_active_session();
                                    cx.notify();
                                })),
                        ),
                )
                .when(!goal.milestones.is_empty() || !goal.protected_paths.is_empty(), |card| {
                    let protected = goal.protected_paths.clone();
                    card.child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(5.))
                            .children(goal.milestones.iter().enumerate().map(|(idx, ms)| {
                                let label = if ms.done {
                                    format!("☑ {}", ms.title)
                                } else {
                                    format!("☐ {}", ms.title)
                                };
                                Button::new(format!("goal-ms-toggle-{idx}"))
                                    .ghost()
                                    .xsmall()
                                    .selected(ms.done)
                                    .child(
                                        div()
                                            .max_w(px(260.))
                                            .truncate()
                                            .text_size(px(11.))
                                            .child(label),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_active_goal_milestone(idx, cx);
                                    }))
                            }))
                            .children(protected.into_iter().enumerate().map(|(pidx, p)| {
                                div()
                                    .id(SharedString::from(format!("goal-prot-{pidx}")))
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(rgba(c.card_user_bg))
                                    .text_size(px(10.5))
                                    .text_color(rgba(c.foreground_subtle))
                                    .child(format!("{}: {p}", self.tr("受保护", "Protected")))
                            })),
                    )
                })
                .when_some(verify_failed_excerpt, |card, excerpt| {
                    card.child(
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(rgba(c.destructive_surface))
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(10.5))
                            .text_color(rgb(c.workflow_error))
                            .truncate()
                            .child(excerpt),
                    )
                })
                .into_any_element(),
        )
    }
}
