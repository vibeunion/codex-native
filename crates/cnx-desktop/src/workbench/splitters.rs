//! Draggable GPUI Resizable Splitters for Left Sidebar, Right Workbench, and Bottom Terminal.

use super::*;
use crate::ui_state::SplitterDragKind;

impl PiDesktopApp {
    pub(super) fn sidebar_resize_splitter(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.colors(cx);
        let active = matches!(
            self.overlay_ui.active_splitter_drag,
            Some(SplitterDragKind::Sidebar { .. })
        );
        let start_w = self.preferences.sidebar_width_px.clamp(220, 420);
        div()
            .id("splitter-left-sidebar")
            .w(px(5.))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .bg(if active {
                colors.link.opacity(0.45)
            } else {
                gpui::transparent_black()
            })
            .hover(|s| s.bg(colors.link.opacity(0.28)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if event.click_count >= 2 {
                        this.preferences.sidebar_width_px = 268;
                        this.overlay_ui.active_splitter_drag = None;
                        this.persist_active_session();
                        cx.notify();
                        return;
                    }
                    this.overlay_ui.active_splitter_drag = Some(SplitterDragKind::Sidebar {
                        start_x: f32::from(event.position.x),
                        start_w,
                    });
                    let _ = window;
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    pub(super) fn right_panel_resize_splitter(
        &self,
        viewport_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let active = matches!(
            self.overlay_ui.active_splitter_drag,
            Some(SplitterDragKind::RightPanel { .. })
        );
        let eff_w = f32::from(crate::ui_primitives::effective_right_panel_width(
            viewport_width,
            self.preferences.right_panel_width_px,
        ))
        .round() as u16;
        div()
            .id("splitter-right-panel")
            .w(px(5.))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .bg(if active {
                colors.link.opacity(0.45)
            } else {
                gpui::transparent_black()
            })
            .hover(|s| s.bg(colors.link.opacity(0.28)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    if event.click_count >= 2 {
                        this.preferences.right_panel_width_px = 420;
                        this.overlay_ui.active_splitter_drag = None;
                        this.persist_active_session();
                        cx.notify();
                        return;
                    }
                    this.overlay_ui.active_splitter_drag = Some(SplitterDragKind::RightPanel {
                        start_x: f32::from(event.position.x),
                        start_w: eff_w,
                    });
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    pub(crate) fn terminal_resize_splitter(
        &self,
        viewport_height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.colors(cx);
        let active = matches!(
            self.overlay_ui.active_splitter_drag,
            Some(SplitterDragKind::Terminal { .. })
        );
        let eff_h = f32::from(crate::ui_primitives::effective_terminal_drawer_height(
            viewport_height,
            self.preferences.terminal_height_px,
        ))
        .round() as u16;
        div()
            .id("splitter-bottom-terminal")
            .w_full()
            .h(px(5.))
            .flex_shrink_0()
            .cursor_row_resize()
            .bg(if active {
                colors.link.opacity(0.45)
            } else {
                gpui::transparent_black()
            })
            .hover(|s| s.bg(colors.link.opacity(0.28)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    if event.click_count >= 2 {
                        this.preferences.terminal_height_px = 240;
                        this.overlay_ui.active_splitter_drag = None;
                        this.persist_active_session();
                        cx.notify();
                        return;
                    }
                    this.overlay_ui.active_splitter_drag = Some(SplitterDragKind::Terminal {
                        start_y: f32::from(event.position.y),
                        start_h: eff_h,
                    });
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    pub(super) fn handle_workbench_splitter_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.overlay_ui.active_splitter_drag.clone() else {
            return;
        };
        if !event.dragging() {
            self.overlay_ui.active_splitter_drag = None;
            this_persist_layout(self);
            cx.notify();
            return;
        }
        let vp = window.viewport_size();
        match drag {
            SplitterDragKind::Sidebar { start_x, start_w } => {
                let dx = f32::from(event.position.x) - start_x;
                let next = (f32::from(start_w) + dx).round().clamp(220.0, 420.0) as u16;
                if self.preferences.sidebar_width_px != next {
                    self.preferences.sidebar_width_px = next;
                    cx.notify();
                }
            }
            SplitterDragKind::RightPanel { start_x, start_w } => {
                // Moving mouse left (negative dx) widens the right panel.
                let dx = start_x - f32::from(event.position.x);
                let max_w = (f32::from(vp.width) * 0.70).max(360.0);
                let next = (f32::from(start_w) + dx).round().clamp(360.0, max_w) as u16;
                if self.preferences.right_panel_width_px != next {
                    self.preferences.right_panel_width_px = next;
                    cx.notify();
                }
            }
            SplitterDragKind::Terminal { start_y, start_h } => {
                // Moving mouse up (negative dy) grows the bottom terminal drawer.
                let dy = start_y - f32::from(event.position.y);
                let max_h = (f32::from(vp.height) * 0.65).max(160.0);
                let next = (f32::from(start_h) + dy).round().clamp(160.0, max_h) as u16;
                if self.preferences.terminal_height_px != next {
                    self.preferences.terminal_height_px = next;
                    cx.notify();
                }
            }
            SplitterDragKind::TerminalPane { .. } => {
                // Split-pane drags are resolved by the terminal split view once attached.
            }
        }
    }

    pub(super) fn handle_workbench_splitter_mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.overlay_ui.active_splitter_drag.take().is_some() {
            this_persist_layout(self);
            cx.notify();
        }
    }
}

fn this_persist_layout(app: &mut PiDesktopApp) {
    app.persist_active_session();
}
