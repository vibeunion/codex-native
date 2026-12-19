//! Pure-GPUI desktop review sub-crate: diff/PR query helpers, typed `DOMAIN_REVIEW`
//! state slots (`GitHubState`, `GitToolsState`, `ReviewUiState`), `ReviewHost` action
//! dispatchers, and `DOMAIN_REVIEW`-gated `ReviewPaneView`.

pub mod diff_model;
pub mod pane_view;
pub mod state;

pub use diff_model::{
    compute_flat_review_rows_sig, matches_hash_number_query, pr_comment_draft_key,
    review_panel_state, AllFilesDiffRow, ReviewPanelState,
};
pub use pane_view::{ReviewPaneHost, ReviewPaneView};
pub use state::{
    dispatch_record_recent_pr, dispatch_select_code_review_inbox_section,
    dispatch_send_review_comments_to_agent, dispatch_switch_code_review_host, GitHubInputs,
    GitHubState, GitToolsState, ReviewUiState,
};
