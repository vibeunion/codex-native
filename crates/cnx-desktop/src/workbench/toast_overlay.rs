use super::*;
use crate::toast_stack::ToastKind;

impl PiDesktopApp {
    pub(super) fn toast_stack_overlay(
        &self,
        colors: &ThemeColors,
        is_dark: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let entries = self.overlay_ui.toast_stack.entries().to_vec();
        let shadows = crate::theme::toast_shadows(is_dark);

        let mut stack = div()
            .id("floating-toast-stack")
            .absolute()
            .top(px(56.))
            .right(px(20.))
            .w(px(336.))
            .v_flex()
            .gap(px(8.));

        for entry in entries {
            let toast_id = entry.id;
            let detail = entry.detail.clone();
            let detail_open = self.overlay_ui.toast_expanded_ids.contains(&toast_id);
            let (glyph, icon_hex) = match entry.kind {
                ToastKind::Success => (Glyph::CircleCheck, colors.accent_green),
                ToastKind::Info => (Glyph::Info, colors.link),
                ToastKind::Warning => (Glyph::TriangleAlert, colors.workflow_active),
                ToastKind::Error => (Glyph::CircleAlert, colors.workflow_error),
            };
            let border_color: Hsla = match entry.kind {
                ToastKind::Error => rgba(colors.destructive_border).into(),
                _ => rgba(colors.toast_border).into(),
            };

            let card = div()
                .id(SharedString::from(format!("floating-toast-{toast_id}")))
                .w_full()
                .rounded(px(16.))
                .bg(rgb(colors.toast_bg))
                .border_1()
                .border_color(border_color)
                .shadow(shadows.clone())
                .px(px(14.))
                .py(px(10.))
                .h_flex()
                .items_start()
                .gap(px(10.))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .pt(px(2.))
                        .flex_shrink_0()
                        .child(Icon::new(glyph).size(px(15.)).text_color(rgb(icon_hex))),
                )
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(self.ui_text(13.))
                                .line_height(px(18.))
                                .font_medium()
                                .text_color(rgb(colors.text_primary))
                                .child(entry.title),
                        )
                        .when_some(detail, |col, detail| {
                            col.child(
                                div()
                                    .id(SharedString::from(format!(
                                        "floating-toast-detail-toggle-{toast_id}"
                                    )))
                                    .cursor_pointer()
                                    .text_size(self.ui_text(11.))
                                    .text_color(rgb(colors.link))
                                    .hover(|s| s.underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.overlay_ui.toast_expanded_ids.remove(&toast_id) {
                                            this.overlay_ui.toast_expanded_ids.insert(toast_id);
                                        }
                                        cx.notify();
                                    }))
                                    .child(if detail_open {
                                        self.tr("收起详情", "Hide details")
                                    } else {
                                        self.tr("详情", "Details")
                                    }),
                            )
                            .when(detail_open, |col| {
                                col.child(
                                    div()
                                        .text_size(self.ui_text(11.5))
                                        .line_height(px(16.))
                                        .text_color(rgba(colors.muted_foreground))
                                        .child(detail),
                                )
                            })
                        }),
                )
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "floating-toast-close-{toast_id}"
                        )))
                        .flex_shrink_0()
                        .w(px(22.))
                        .h(px(22.))
                        .rounded(px(6.))
                        .h_flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(rgba(colors.foreground_subtlest))
                        .hover(|s| {
                            s.bg(rgba(colors.hover))
                                .text_color(rgb(colors.text_primary))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dismiss_toast(toast_id, cx);
                        }))
                        .child(Icon::new(Glyph::X).size(px(13.))),
                );

            stack = stack.child(card);
        }

        stack
    }
}
