use super::*;
use crate::frame_telemetry::SubViewKind;

fn should_wake_sub_view(
    gate_active: bool,
    root_epoch: u64,
    domain_epoch: u64,
    last_seen: &mut (u64, u64),
) -> bool {
    let current = (root_epoch, domain_epoch);
    if !gate_active {
        *last_seen = current;
        return true;
    }
    if *last_seen != current {
        *last_seen = current;
        return true;
    }
    false
}

fn observe_sub_view_decision(
    app: &Entity<PiDesktopApp>,
    kind: SubViewKind,
    domain_epoch_fn: fn(&crate::ui_state::DomainRenderEpochs) -> u64,
    last_seen: &mut (u64, u64),
    cx: &App,
) -> bool {
    let app_ref = app.read(cx);
    let sv = &app_ref.sub_views;
    let gate_active = sv.domain_gate_active.get();
    let cur = sv.epochs.get();
    let decision = should_wake_sub_view(
        gate_active,
        cur.root_broadcast,
        domain_epoch_fn(&cur),
        last_seen,
    );
    if gate_active {
        app_ref
            .caches
            .frame_telemetry
            .borrow_mut()
            .record_wake_decision(kind, decision);
    }
    decision
}

/// Independent GPUI entity sub-view for the bottom composer bar.
/// Typing in `input_state` notifies only this entity instead of the full window.
pub(crate) struct ComposerView {
    app: Entity<PiDesktopApp>,
    last_seen_epochs: (u64, u64),
}

impl ComposerView {
    pub(crate) fn new(app: Entity<PiDesktopApp>, cx: &mut Context<Self>) -> Self {
        let ep = app.read(cx).sub_views.epochs.get();
        cx.observe(&app, |this, app, cx| {
            if observe_sub_view_decision(
                &app,
                SubViewKind::Composer,
                |e| e.composer,
                &mut this.last_seen_epochs,
                cx,
            ) {
                cx.notify();
            }
        })
        .detach();
        Self {
            app,
            last_seen_epochs: (ep.root_broadcast, ep.composer),
        }
    }
}

impl Render for ComposerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t0 = std::time::Instant::now();
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let content_width = self.app.read(cx).composer_content_width(window);
        let el = self.app.update(cx, |app, cx| {
            if app.skill_prompt.prompt_library_open || app.skill_prompt.prompt_history_search_open {
                app.ensure_skill_prompt_inputs(window, cx);
            }
            if app.overlay_ui.pending_mcp_elicitation.is_some() {
                app.ensure_mcp_ui_inputs(window, cx);
            }
            app.composer(content_width, &colors, window, cx)
        });
        let now = std::time::Instant::now();
        self.app
            .read(cx)
            .caches
            .frame_telemetry
            .borrow_mut()
            .record_sub_view_render(
                SubViewKind::Composer,
                now.saturating_duration_since(t0),
                now,
            );
        el
    }
}

/// Independent GPUI entity sub-view for the bottom PTY / command island (or detached terminal window).
/// High-frequency PTY polling notifies only this entity instead of the full window.
pub(crate) struct TerminalDrawerView {
    app: Entity<PiDesktopApp>,
    last_seen_epochs: (u64, u64),
}

impl TerminalDrawerView {
    pub(crate) fn new(app: Entity<PiDesktopApp>, cx: &mut Context<Self>) -> Self {
        let ep = app.read(cx).sub_views.epochs.get();
        cx.observe(&app, |this, app, cx| {
            if observe_sub_view_decision(
                &app,
                SubViewKind::TerminalDrawer,
                |e| e.terminal,
                &mut this.last_seen_epochs,
                cx,
            ) {
                cx.notify();
            }
        })
        .detach();
        Self {
            app,
            last_seen_epochs: (ep.root_broadcast, ep.terminal),
        }
    }
}

impl Render for TerminalDrawerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t0 = std::time::Instant::now();
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let (detached, pref_h) = {
            let app = self.app.read(cx);
            (
                app.terminal_ui.terminal_detached,
                app.preferences.terminal_height_px,
            )
        };
        let fixed_height = if detached {
            None
        } else {
            Some(crate::ui_primitives::effective_terminal_drawer_height(
                window.viewport_size().height,
                pref_h,
            ))
        };
        let el = self.app.update(cx, |app, cx| {
            app.sync_terminal_workspaces(cx);
            if app.dev_preview.agent_proc_expanded_id.is_some() {
                app.ensure_dev_preview_inputs(window, cx);
            }
            app.terminal_drawer_surface(&colors, fixed_height, cx)
        });
        let now = std::time::Instant::now();
        self.app
            .read(cx)
            .caches
            .frame_telemetry
            .borrow_mut()
            .record_sub_view_render(
                SubViewKind::TerminalDrawer,
                now.saturating_duration_since(t0),
                now,
            );
        el
    }
}

/// Independent GPUI entity sub-view for the right-hand Side-Pane Island (or detached side-pane window).
pub(crate) struct ReviewPaneView {
    app: Entity<PiDesktopApp>,
    last_seen_epochs: (u64, u64),
}

impl ReviewPaneView {
    pub(crate) fn new(app: Entity<PiDesktopApp>, cx: &mut Context<Self>) -> Self {
        let ep = app.read(cx).sub_views.epochs.get();
        cx.observe(&app, |this, app, cx| {
            if observe_sub_view_decision(
                &app,
                SubViewKind::ReviewPane,
                |e| e.review,
                &mut this.last_seen_epochs,
                cx,
            ) {
                cx.notify();
            }
        })
        .detach();
        Self {
            app,
            last_seen_epochs: (ep.root_broadcast, ep.review),
        }
    }
}

impl Render for ReviewPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t0 = std::time::Instant::now();
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let el = self.app.update(cx, |app, cx| {
            match app.overlay_ui.right_panel_tab {
                RightPanelTab::GitHub => app.ensure_github_inputs(window, cx),
                RightPanelTab::Preview => app.ensure_dev_preview_inputs(window, cx),
                _ => {}
            }
            app.review_view_with_window(Some(window), &colors, cx)
        });
        let now = std::time::Instant::now();
        self.app
            .read(cx)
            .caches
            .frame_telemetry
            .borrow_mut()
            .record_sub_view_render(
                SubViewKind::ReviewPane,
                now.saturating_duration_since(t0),
                now,
            );
        el
    }
}

/// Independent GPUI entity sub-view for the left navigation & session sidebar.
pub(crate) struct SidebarView {
    app: Entity<PiDesktopApp>,
    last_seen_epochs: (u64, u64),
}

impl SidebarView {
    pub(crate) fn new(app: Entity<PiDesktopApp>, cx: &mut Context<Self>) -> Self {
        let ep = app.read(cx).sub_views.epochs.get();
        cx.observe(&app, |this, app, cx| {
            if observe_sub_view_decision(
                &app,
                SubViewKind::Sidebar,
                |e| e.sidebar,
                &mut this.last_seen_epochs,
                cx,
            ) {
                cx.notify();
            }
        })
        .detach();
        Self {
            app,
            last_seen_epochs: (ep.root_broadcast, ep.sidebar),
        }
    }
}

impl Render for SidebarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t0 = std::time::Instant::now();
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let el = self.app.update(cx, |app, cx| app.sidebar(&colors, cx));
        let now = std::time::Instant::now();
        self.app
            .read(cx)
            .caches
            .frame_telemetry
            .borrow_mut()
            .record_sub_view_render(SubViewKind::Sidebar, now.saturating_duration_since(t0), now);
        el
    }
}

/// Independent GPUI entity sub-view for the center chat timeline (`app.chat()`).
/// Pure `TextDelta` / `Thought` streaming batches notify only this entity, leaving
/// `SidebarView`, `ReviewPaneView`, and `TerminalDrawerView` clean during token streaming.
pub(crate) struct TranscriptView {
    app: Entity<PiDesktopApp>,
    last_seen_epochs: (u64, u64),
}

impl TranscriptView {
    pub(crate) fn new(app: Entity<PiDesktopApp>, cx: &mut Context<Self>) -> Self {
        let ep = app.read(cx).sub_views.epochs.get();
        cx.observe(&app, |this, app, cx| {
            if observe_sub_view_decision(
                &app,
                SubViewKind::Transcript,
                |e| e.transcript,
                &mut this.last_seen_epochs,
                cx,
            ) {
                cx.notify();
            }
        })
        .detach();
        Self {
            app,
            last_seen_epochs: (ep.root_broadcast, ep.transcript),
        }
    }
}

impl Render for TranscriptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t0 = std::time::Instant::now();
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let el = self.app.update(cx, |app, cx| app.chat(window, &colors, cx));
        let now = std::time::Instant::now();
        self.app
            .read(cx)
            .caches
            .frame_telemetry
            .borrow_mut()
            .record_sub_view_render(
                SubViewKind::Transcript,
                now.saturating_duration_since(t0),
                now,
            );
        el
    }
}

#[cfg(test)]
mod tests {
    use super::should_wake_sub_view;

    #[test]
    fn domain_gated_sub_view_skips_unrelated_epoch_updates() {
        let mut seen = (0u64, 0u64);
        assert!(!should_wake_sub_view(true, 0, 0, &mut seen));
        assert!(should_wake_sub_view(true, 0, 1, &mut seen));
        assert_eq!(seen, (0, 1));
        assert!(!should_wake_sub_view(true, 0, 1, &mut seen));
        assert!(should_wake_sub_view(false, 0, 1, &mut seen));
    }
}
