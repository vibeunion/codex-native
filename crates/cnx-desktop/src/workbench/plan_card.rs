//! Interactive Editable Execution Blueprint card for Plan-First approval and fresh-context handoff.

use super::*;

impl PiDesktopApp {
    pub(crate) fn toggle_blueprint_step_action(&mut self, step_idx: usize, cx: &mut Context<Self>) {
        if let Some(plan) = self
            .task_states
            .get_mut(&self.session.id)
            .and_then(|s| s.plan_candidate.as_mut())
        {
            let bp = plan.ensure_blueprint();
            if bp.toggle_step(step_idx) {
                self.persist_active_session();
                self.notify_composer(cx);
            }
        }
    }

    pub(crate) fn move_blueprint_step_action(
        &mut self,
        step_idx: usize,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        if let Some(plan) = self
            .task_states
            .get_mut(&self.session.id)
            .and_then(|s| s.plan_candidate.as_mut())
        {
            let bp = plan.ensure_blueprint();
            if bp.move_step(step_idx, delta) {
                self.persist_active_session();
                self.notify_composer(cx);
            }
        }
    }

    pub(super) fn render_editable_blueprint_steps_list(
        &self,
        c: ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let plan = self
            .task_states
            .get(&self.session.id)
            .and_then(|s| s.plan_candidate.as_ref())?;
        let bp = match &plan.blueprint {
            Some(existing) => existing.clone(),
            None => cnx_app::plan_blueprint::parse_plan_markdown_into_blueprint(
                &plan.message_id,
                plan.revision,
                &plan.content,
            ),
        };
        if bp.steps.is_empty() {
            return None;
        }

        let used_tokens = self
            .task_states
            .get(&self.session.id)
            .map(|s| s.tokens)
            .unwrap_or(0);
        let recommend_fresh_pct =
            cnx_app::plan_blueprint::should_recommend_fresh_context_handoff(used_tokens, 128_000);
        let enabled_count = bp.enabled_count();
        let total_count = bp.steps.len();

        let is_office_wb =
            self.preferences.workbench_mode == cnx_runtime::WorkbenchMode::OfficeResearch;
        let max_visible_steps = if is_office_wb { 6 } else { 8 };
        let hidden_steps = total_count.saturating_sub(max_visible_steps);
        let fresh_tip = self.tr(
            "上下文占用已超过 75%，建议净空上下文后再执行本蓝图以降低幻觉",
            "Context usage is above 75%; start a fresh-context handoff before running this blueprint",
        );

        let el = div()
            .w_full()
            .mt_1()
            .px_2()
            .py_1p5()
            .rounded(px(8.))
            .border_1()
            .border_color(rgba(c.card_border))
            .bg(rgb(c.card_bg))
            .v_flex()
            .gap_0p5()
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(rgba(c.foreground_subtle))
                            .child(if self.language == Language::Chinese {
                                format!("蓝图 {enabled_count}/{total_count}")
                            } else {
                                format!("Blueprint {enabled_count}/{total_count}")
                            }),
                    )
                    .when_some(recommend_fresh_pct, |hdr, pct| {
                        hdr.child(
                            div()
                                .id("bp-fresh-context-badge")
                                .px_1p5()
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(rgba(0xf59e0b22))
                                .text_size(px(10.))
                                .text_color(rgb(0xd97706))
                                .tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(fresh_tip)
                                        .build(window, cx)
                                })
                                .child(if self.language == Language::Chinese {
                                    format!("上下文 {pct}% · 建议净空")
                                } else {
                                    format!("{pct}% used · Fresh handoff")
                                }),
                        )
                    }),
            )
            .children(
                bp.steps
                    .into_iter()
                    .enumerate()
                    .take(max_visible_steps)
                    .map(|(idx, step)| {
                        let enabled = step.enabled;
                        div()
                            .h_flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .py(px(1.))
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        Button::new(("bp-step-toggle", idx))
                                            .ghost()
                                            .xsmall()
                                            .selected(enabled)
                                            .child(if enabled { "☑" } else { "☐" })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_blueprint_step_action(idx, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(if enabled {
                                                rgb(c.text_primary)
                                            } else {
                                                rgba(c.foreground_subtle)
                                            })
                                            .truncate()
                                            .child(format!("{}. {}", idx + 1, step.title)),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_0p5()
                                    .flex_shrink_0()
                                    .child(
                                        Button::new(("bp-step-up", idx))
                                            .ghost()
                                            .xsmall()
                                            .disabled(idx == 0)
                                            .child("↑")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.move_blueprint_step_action(idx, -1, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(("bp-step-down", idx))
                                            .ghost()
                                            .xsmall()
                                            .disabled(idx + 1 >= total_count)
                                            .child("↓")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.move_blueprint_step_action(idx, 1, cx);
                                            })),
                                    ),
                            )
                    }),
            )
            .when(hidden_steps > 0, |col| {
                col.child(
                    div()
                        .pt(px(2.))
                        .text_size(px(10.))
                        .text_color(rgba(c.foreground_subtle))
                        .child(if self.language == Language::Chinese {
                            format!("另有 {hidden_steps} 步已折叠，执行时按启用状态运行")
                        } else {
                            format!("{hidden_steps} more step(s) collapsed")
                        }),
                )
            })
            .into_any_element();
        Some(el)
    }
}
