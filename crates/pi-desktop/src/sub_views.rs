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
        let content_width = self
            .app
            .read(cx)
            .composer_content_width(window);
        self.app
            .update(cx, |app, cx| app.composer(content_width, &colors, window, cx))
    }
}

/// Independent GPUI entity sub-view for the bottom PTY / command drawer.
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
        let height = crate::panels::command_drawer_height(window.viewport_size().height);
        self.app
            .update(cx, |app, cx| app.terminal_drawer(&colors, height, cx))
    }
}

/// Independent GPUI entity sub-view for the right-hand Review / Files / Search / Preview pane.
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = if Theme::global(cx).is_dark() {
            ThemeColors::dark()
        } else {
            ThemeColors::light()
        };
        self.app
            .update(cx, |app, cx| app.review_view(&colors, cx))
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
        self.app
            .update(cx, |app, cx| app.chat(window, &colors, cx))
    }
}
