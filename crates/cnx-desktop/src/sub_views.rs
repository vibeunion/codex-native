use super::*;

/// Independent GPUI entity sub-view for the bottom composer bar.
/// Typing in `input_state` notifies only this entity instead of the full window.
pub(crate) struct ComposerView {
    app: Entity<PiDesktopApp>,
}

impl ComposerView {
    pub(crate) fn new(app: Entity<PiDesktopApp>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self { app }
    }
}

impl Render for ComposerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        let content_width = self.app.read(cx).composer_content_width(window);
        self.app.update(cx, |app, cx| {
            if app.skill_prompt.prompt_library_open || app.skill_prompt.prompt_history_search_open {
                app.ensure_skill_prompt_inputs(window, cx);
            }
            if app.overlay_ui.pending_mcp_elicitation.is_some() {
                app.ensure_mcp_ui_inputs(window, cx);
            }
            app.composer(content_width, &colors, window, cx)
        })
    }
}

/// Independent GPUI entity sub-view for the bottom PTY / command island (or detached terminal window).
/// High-frequency PTY polling notifies only this entity instead of the full window.
pub(crate) struct TerminalDrawerView {
    app: Entity<PiDesktopApp>,
}

impl TerminalDrawerView {
    pub(crate) fn new(app: Entity<PiDesktopApp>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self { app }
    }
}

impl Render for TerminalDrawerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        self.app.update(cx, |app, cx| {
            app.sync_terminal_workspaces(cx);
            if app.dev_preview.agent_proc_expanded_id.is_some() {
                app.ensure_dev_preview_inputs(window, cx);
            }
            app.terminal_drawer_surface(&colors, fixed_height, cx)
        })
    }
}

/// Independent GPUI entity sub-view for the right-hand Side-Pane Island (or detached side-pane window).
pub(crate) struct ReviewPaneView {
    app: Entity<PiDesktopApp>,
}

impl ReviewPaneView {
    pub(crate) fn new(app: Entity<PiDesktopApp>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self { app }
    }
}

impl Render for ReviewPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        self.app.update(cx, |app, cx| {
            match app.overlay_ui.right_panel_tab {
                RightPanelTab::GitHub => app.ensure_github_inputs(window, cx),
                RightPanelTab::Preview => app.ensure_dev_preview_inputs(window, cx),
                _ => {}
            }
            app.review_view_with_window(Some(window), &colors, cx)
        })
    }
}

/// Independent GPUI entity sub-view for the left navigation & session sidebar.
pub(crate) struct SidebarView {
    app: Entity<PiDesktopApp>,
}

impl SidebarView {
    pub(crate) fn new(app: Entity<PiDesktopApp>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self { app }
    }
}

impl Render for SidebarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        self.app.update(cx, |app, cx| app.sidebar(&colors, cx))
    }
}

/// Independent GPUI entity sub-view for the center chat timeline (`app.chat()`).
/// Pure `TextDelta` / `Thought` streaming batches notify only this entity, leaving
/// `SidebarView`, `ReviewPaneView`, and `TerminalDrawerView` clean during token streaming.
pub(crate) struct TranscriptView {
    app: Entity<PiDesktopApp>,
}

impl TranscriptView {
    pub(crate) fn new(app: Entity<PiDesktopApp>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self { app }
    }
}

impl Render for TranscriptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        self.app.update(cx, |app, cx| app.chat(window, &colors, cx))
    }
}
