use super::*;

impl PiDesktopApp {
    pub fn open_review_turn_file(
        &mut self,
        turn_id: String,
        file: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workflow_pane.is_some() {
            self.close_workflow_pane(window, cx);
        }
        self.review.mode = review::ReviewMode::LastTurn;
        self.review_ui.review_turn_id = Some(turn_id);
        self.review_ui.review_visible = true;
        self.overlay_ui.right_panel_tab = RightPanelTab::Diff;
        if let Some(file) = file {
            self.open_review_file(file, window, cx);
        } else {
            self.refresh_review(cx);
            self.scroll_ui.root_focus.focus(window, cx);
            cx.notify();
        }
    }
}
