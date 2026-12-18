use super::*;

pub(crate) fn select_latest_floating_answer_preview(
    messages: &[cnx_runtime::Message],
    dismissed_id: Option<&str>,
    is_executing: bool,
) -> Option<(String, String)> {
    let msg = messages
        .iter()
        .rev()
        .find(|m| m.role == cnx_runtime::Role::Assistant && !m.content.trim().is_empty())?;
    if !is_executing && dismissed_id == Some(msg.id.as_str()) {
        return None;
    }
    let trimmed = msg.content.trim();
    let preview = if trimmed.chars().count() > 420 {
        let mut s: String = trimmed.chars().take(420).collect();
        s.push('…');
        s
    } else {
        trimmed.to_string()
    };
    Some((msg.id.clone(), preview))
}

impl PiDesktopApp {
    pub(super) fn side_pane_floating_composer_overlay(
        &self,
        colors: &ThemeColors,
        is_dark: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let shadows = crate::theme::toast_shadows(is_dark);

        if self.overlay_ui.side_pane_float_minimized {
            return div()
                .id("side-pane-float-min-anchor")
                .absolute()
                .bottom(px(18.))
                .right(px(22.))
                .child(
                    div()
                        .id("side-pane-float-restore-circle")
                        .w(px(42.))
                        .h(px(42.))
                        .rounded_full()
                        .border_1()
                        .border_color(if self.is_executing {
                            rgb(colors.workspace_admission_unread)
                        } else {
                            rgba(colors.card_border)
                        })
                        .bg(rgb(colors.card_bg))
                        .shadow(shadows)
                        .h_flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.overlay_ui.side_pane_float_minimized = false;
                            cx.notify();
                        }))
                        .child(Icon::new(Glyph::MessageSquare).size(px(16.)).text_color(
                            if self.is_executing {
                                rgb(colors.workspace_admission_unread)
                            } else {
                                rgb(colors.text_primary)
                            },
                        )),
                );
        }

        let answer_opt = select_latest_floating_answer_preview(
            &self.session.messages,
            self.overlay_ui
                .side_pane_float_answer_dismissed_id
                .as_deref(),
            self.is_executing,
        );
        let draft_empty = self.input_state.read(cx).value().trim().is_empty()
            && self.active_draft_images().is_empty()
            && self.active_draft_pasted_snippets().is_empty();

        div()
            .id("side-pane-float-composer-layer")
            .absolute()
            .bottom(px(16.))
            .left_0()
            .right_0()
            .h_flex()
            .justify_center()
            .px(px(20.))
            .child(
                div()
                    .w_full()
                    .max_w(px(680.))
                    .v_flex()
                    .gap(px(8.))
                    .when_some(answer_opt, |col, (ans_id, ans_text)| {
                        col.child(
                            div()
                                .id("side-pane-float-answer-bubble")
                                .w_full()
                                .rounded(px(16.))
                                .border_1()
                                .border_color(rgba(colors.card_border))
                                .bg(rgb(colors.card_bg))
                                .shadow(shadows.clone())
                                .px(px(14.))
                                .py(px(10.))
                                .h_flex()
                                .items_start()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .id("side-pane-float-answer-scroll")
                                        .flex_1()
                                        .min_w_0()
                                        .max_h(px(150.))
                                        .overflow_y_scroll()
                                        .text_size(self.ui_text(13.))
                                        .line_height(relative(1.48))
                                        .text_color(rgb(colors.text_primary))
                                        .child(ans_text),
                                )
                                .child(
                                    div()
                                        .id("side-pane-float-answer-close")
                                        .w(px(24.))
                                        .h(px(24.))
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .bg(rgba(colors.hover))
                                        .h_flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.overlay_ui.side_pane_float_answer_dismissed_id =
                                                Some(ans_id.clone());
                                            cx.notify();
                                        }))
                                        .child(
                                            Icon::new(Glyph::X)
                                                .size(px(12.))
                                                .text_color(rgba(colors.foreground_subtle)),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("side-pane-float-composer-shell")
                            .w_full()
                            .rounded(px(16.))
                            .border_1()
                            .border_color(rgba(colors.card_border))
                            .bg(rgb(colors.card_bg))
                            .shadow(shadows)
                            .px(px(12.))
                            .py(px(8.))
                            .v_flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .w_full()
                                    .child(gpui_kit::component::input::Textarea::new(
                                        &self.input_state,
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                Button::new("side-pane-exit-full-view")
                                                    .ghost()
                                                    .xsmall()
                                                    .rounded(px(8.))
                                                    .child(self.tr("恢复双栏", "Exit Full View"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.overlay_ui.side_pane_full_view = false;
                                                        cx.notify();
                                                    })),
                                            )
                                            .when(self.is_executing, |row| {
                                                row.child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(
                                                            colors.workspace_admission_unread
                                                        ))
                                                        .child(
                                                            self.tr("Agent 执行中…", "Running…"),
                                                        ),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .id("side-pane-float-minimize-circle")
                                                    .w(px(26.))
                                                    .h(px(26.))
                                                    .rounded_full()
                                                    .bg(rgba(colors.hover))
                                                    .h_flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.overlay_ui.side_pane_float_minimized =
                                                            true;
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        Icon::new(Glyph::ChevronDown)
                                                            .size(px(13.))
                                                            .text_color(rgba(
                                                                colors.foreground_subtle,
                                                            )),
                                                    ),
                                            )
                                            .child(if self.is_executing {
                                                Button::new("side-pane-float-stop")
                                                    .secondary()
                                                    .xsmall()
                                                    .rounded(px(8.))
                                                    .child(self.tr("停止", "Stop"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.stop_run(cx);
                                                    }))
                                                    .into_any_element()
                                            } else {
                                                Button::new("side-pane-float-send")
                                                    .primary()
                                                    .xsmall()
                                                    .rounded(px(8.))
                                                    .disabled(draft_empty)
                                                    .child(self.tr("发送", "Send"))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.overlay_ui
                                                            .side_pane_float_answer_dismissed_id =
                                                            None;
                                                        this.trigger_send(window, cx);
                                                    }))
                                                    .into_any_element()
                                            }),
                                    ),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod side_pane_float_tests {
    use super::select_latest_floating_answer_preview;
    use cnx_runtime::Message;

    #[std::prelude::v1::test]
    fn selects_latest_assistant_answer_and_honors_dismiss_until_executing() {
        let mut m1 = Message::user("Explain diff".to_string());
        m1.id = "u1".into();
        let mut m2 = Message::assistant("The diff adds 7-state Git colors.".to_string());
        m2.id = "a1".into();
        let msgs = vec![m1, m2];

        assert_eq!(
            select_latest_floating_answer_preview(&msgs, None, false),
            Some(("a1".into(), "The diff adds 7-state Git colors.".into()))
        );
        assert_eq!(
            select_latest_floating_answer_preview(&msgs, Some("a1"), false),
            None
        );
        assert!(select_latest_floating_answer_preview(&msgs, Some("a1"), true).is_some());
    }
}
