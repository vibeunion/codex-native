//! Multi-Variant Worktree Scorecard banner with diff stats, verification badge,
//! runner-up worktree retention toggle, and 1-click merge-conflict handoff.

use super::*;

impl PiDesktopApp {
    pub(crate) fn toggle_arena_keep_runner_ups(&mut self, cx: &mut Context<Self>) {
        if let Some(ref mut arena) = self.aux_ui.active_arena {
            arena.keep_runner_ups = !arena.keep_runner_ups;
            cx.notify();
        }
    }

    pub(crate) fn route_arena_conflicts_to_review(&mut self, cx: &mut Context<Self>) {
        self.review_ui.review_visible = true;
        self.refresh_review(cx);
        self.notify_review(cx);
        cx.notify();
    }

    pub(super) fn render_arena_scorecard_banner(
        &self,
        arena: &desktop_state::ArenaRun,
        c: ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let keep_runners = arena.keep_runner_ups;
        let conflict_count = arena.conflict_files.len();

        div()
            .w_full()
            .px_2p5()
            .py_1p5()
            .border_b_1()
            .border_color(rgba(c.card_border))
            .bg(rgba(c.card_user_bg))
            .v_flex()
            .gap_1p5()
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(self.ui_text(11.5))
                            .font_semibold()
                            .text_color(rgb(c.text_primary))
                            .child(if self.language == Language::Chinese {
                                format!("多方案评分卡 · {} 个工作区", arena.candidates.len())
                            } else {
                                format!("Worktree Scorecard · {} variants", arena.candidates.len())
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .when(conflict_count > 0, |bar| {
                                bar.child(
                                    Button::new("arena-resolve-conflicts-btn")
                                        .secondary()
                                        .xsmall()
                                        .child(if self.language == Language::Chinese {
                                            format!("解决 {conflict_count} 处冲突 ↗")
                                        } else {
                                            format!("Resolve {conflict_count} Conflict(s) ↗")
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.route_arena_conflicts_to_review(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("arena-keep-runners-btn")
                                    .ghost()
                                    .xsmall()
                                    .selected(keep_runners)
                                    .child(self.tr("保留次优分支", "Keep Runner-Ups"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_arena_keep_runner_ups(cx);
                                    })),
                            )
                            .child(
                                Button::new("arena-dismiss-btn")
                                    .ghost()
                                    .xsmall()
                                    .child("×")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dismiss_active_arena(cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(arena.candidates.iter().map(|cand| {
                        let view_id = cand.session_id.clone();
                        let pick_id = cand.session_id.clone();
                        let done = cand.status == "completed";
                        let status_label = if self.language == Language::Chinese {
                            if done {
                                "已完成"
                            } else if cand.status == "running" {
                                "运行中"
                            } else {
                                cand.status.as_str()
                            }
                        } else {
                            cand.status.as_str()
                        };
                        let scorecard = cand.scorecard_summary();
                        div()
                            .flex_1()
                            .min_w(px(176.))
                            .p_1p5()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgba(c.card_border))
                            .bg(rgb(c.card_bg))
                            .v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_semibold()
                                            .child(cand.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(if done {
                                                rgb(c.accent_green)
                                            } else {
                                                rgb(c.link)
                                            })
                                            .child(status_label.to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgba(c.foreground_subtle))
                                    .truncate()
                                    .child(format!(
                                        "{} · {} · {} tok · {}s",
                                        cand.model_id, scorecard, cand.tokens, cand.elapsed_secs
                                    )),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new(format!("arena-view-{}", cand.session_id))
                                            .ghost()
                                            .xsmall()
                                            .child(self.tr("查看 Diff", "Inspect"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.activate_conversation(&view_id, window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("arena-pick-{}", cand.session_id))
                                            .primary()
                                            .xsmall()
                                            .disabled(!done)
                                            .child(self.tr("采纳胜出", "Pick Winner"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.select_arena_winner_action(
                                                    pick_id.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                    })),
            )
            .into_any_element()
    }
}
