//! Draggable GPUI Resizable Splitters for Left Sidebar, Right Side-Pane Island,
//! Bottom Terminal Island, and Recursive Binary Terminal Panes.
//!
//! Geometry & interaction follow ZCode `docs/design/workspace-independent-panels.md`:
//! - `4px` transparent hit zone (`w(px(4.))` or `h(px(4.))`) acting as the island gutter
//! - Centered `2px` rounded `sky` indicator line (`0x0ea5e9` light / `0x38bdf8` dark)
//!   inset `12px` from ends so it never collides with `12px` island corner radii
//! - Hidden at rest (`opacity(0.)`), revealed on `.group_hover(...)` or active drag

use super::*;
use crate::terminal_split::SplitAxis;
use crate::ui_state::SplitterDragKind;

#[inline]
pub(crate) fn splitter_sky_hex(is_dark: bool) -> u32 {
    if is_dark {
        0x38bdf8
    } else {
        0x0ea5e9
    }
}

impl PiDesktopApp {
    pub(super) fn sidebar_resize_splitter(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_dark = Theme::global(cx).is_dark();
        let sky = rgb(splitter_sky_hex(is_dark));
        let active = matches!(
            self.overlay_ui.active_splitter_drag,
            Some(SplitterDragKind::Sidebar { .. })
        );
        let start_w = self.preferences.sidebar_width_px.clamp(220, 420);
        div()
            .id("splitter-left-sidebar")
            .group("splitter-left-sidebar-grp")
            .w(px(4.))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .h_flex()
            .items_stretch()
            .justify_center()
            .child(
                div()
                    .w(px(2.))
                    .my(px(12.))
                    .rounded(px(999.))
                    .bg(sky)
                    .opacity(if active { 1.0 } else { 0.0 })
                    .group_hover("splitter-left-sidebar-grp", |s| s.opacity(1.0)),
            )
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
        let is_dark = Theme::global(cx).is_dark();
        let sky = rgb(splitter_sky_hex(is_dark));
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
            .group("splitter-right-panel-grp")
            .w(px(4.))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .h_flex()
            .items_stretch()
            .justify_center()
            .child(
                div()
                    .w(px(2.))
                    .my(px(12.))
                    .rounded(px(999.))
                    .bg(sky)
                    .opacity(if active { 1.0 } else { 0.0 })
                    .group_hover("splitter-right-panel-grp", |s| s.opacity(1.0)),
            )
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
        let is_dark = Theme::global(cx).is_dark();
        let sky = rgb(splitter_sky_hex(is_dark));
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
            .group("splitter-bottom-terminal-grp")
            .w_full()
            .h(px(4.))
            .flex_shrink_0()
            .cursor_row_resize()
            .v_flex()
            .items_stretch()
            .justify_center()
            .child(
                div()
                    .h(px(2.))
                    .mx(px(12.))
                    .rounded(px(999.))
                    .bg(sky)
                    .opacity(if active { 1.0 } else { 0.0 })
                    .group_hover("splitter-bottom-terminal-grp", |s| s.opacity(1.0)),
            )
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

    pub(crate) fn update_terminal_pane_splitter_drag(
        &mut self,
        mouse_x: f32,
        mouse_y: f32,
        dragging: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(SplitterDragKind::TerminalPane {
            group_id,
            split_id,
            axis,
            start_pos,
            span_px,
            start_ratio,
        }) = self.overlay_ui.active_splitter_drag.clone()
        else {
            return false;
        };
        if !dragging {
            self.overlay_ui.active_splitter_drag = None;
            this_persist_layout(self);
            self.notify_terminal(cx);
            return true;
        }
        let cursor_pos = match axis {
            SplitAxis::Horizontal => mouse_x,
            SplitAxis::Vertical => mouse_y,
        };
        let delta = cursor_pos - start_pos;
        let next_ratio = (start_ratio + delta / span_px.max(80.0)).clamp(0.15, 0.85);
        if let Some(ws) = self
            .terminal_ui
            .terminal_workspaces
            .iter_mut()
            .find(|w| w.group_id == group_id)
        {
            if ws.root.set_split_ratio(&split_id, next_ratio) {
                self.notify_terminal(cx);
            }
        }
        true
    }

    pub(super) fn handle_workbench_splitter_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.update_terminal_pane_splitter_drag(
            f32::from(event.position.x),
            f32::from(event.position.y),
            event.dragging(),
            cx,
        ) {
            return;
        }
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
                // Moving mouse up (negative dy) grows the bottom terminal island.
                let dy = start_y - f32::from(event.position.y);
                let max_h = (f32::from(vp.height) * 0.65).max(160.0);
                let next = (f32::from(start_h) + dy).round().clamp(160.0, max_h) as u16;
                if self.preferences.terminal_height_px != next {
                    self.preferences.terminal_height_px = next;
                    cx.notify();
                }
            }
            SplitterDragKind::TerminalPane { .. } => {}
        }
    }

    pub(crate) fn handle_workbench_splitter_mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.overlay_ui.active_splitter_drag.take().is_some() {
            this_persist_layout(self);
            cx.notify();
        }
    }
}

fn this_persist_layout(app: &mut PiDesktopApp) {
    app.persist_active_session();
}
