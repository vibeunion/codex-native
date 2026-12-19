//! Pure-leaf review diff, filter, and signature helpers with zero dependency on `cnx-desktop`.

use cnx_app::github::CodeReviewHost;
use cnx_app::review;
use gpui_kit::gpui::SharedString;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewPanelState {
    Loading,
    Error,
    Empty,
    Ready,
}

#[derive(Clone, Debug)]
pub enum AllFilesDiffRow {
    FileHeader {
        path: String,
        collapsed: bool,
    },
    EmptyNotice,
    HunkHeader(SharedString),
    Line {
        bg_rgba: u32,
        prefix: &'static str,
        text: SharedString,
    },
}

pub fn review_panel_state(
    loading: bool,
    has_error: bool,
    visible_file_count: usize,
) -> ReviewPanelState {
    if loading {
        ReviewPanelState::Loading
    } else if has_error {
        ReviewPanelState::Error
    } else if visible_file_count == 0 {
        ReviewPanelState::Empty
    } else {
        ReviewPanelState::Ready
    }
}

pub fn compute_flat_review_rows_sig(
    diff_hash: u64,
    selected_file: &str,
    comments: &[review::ReviewComment],
    comment_target: Option<&(String, usize)>,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    diff_hash.hash(&mut hasher);
    selected_file.hash(&mut hasher);
    comment_target.hash(&mut hasher);
    for comment in comments {
        if comment.file_path == selected_file {
            comment.id.hash(&mut hasher);
            comment.line_number.hash(&mut hasher);
            comment.line_content.hash(&mut hasher);
            comment.body.hash(&mut hasher);
        }
    }
    hasher.finish()
}

pub fn matches_hash_number_query(num: u64, q: &str) -> bool {
    let trimmed = q.trim();
    if trimmed.is_empty() {
        return true;
    }
    let q_digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !q_digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut buf = [0u8; 24];
    let mut pos = buf.len();
    let mut n = num;
    loop {
        pos -= 1;
        buf[pos] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    pos -= 1;
    buf[pos] = b'#';
    let s = std::str::from_utf8(&buf[pos..]).unwrap_or("");
    let q_check = if trimmed.starts_with('#') {
        trimmed
    } else {
        q_digits
    };
    s.contains(q_check)
}

pub fn pr_comment_draft_key(
    host: CodeReviewHost,
    ws_key: &str,
    pr_num: u64,
    path: &str,
    line: usize,
) -> String {
    let h = match host {
        CodeReviewHost::GitHub => "gh",
        CodeReviewHost::GitLab => "gl",
    };
    format!("{h}:{}:{pr_num}:{}:{line}", ws_key.trim(), path.trim())
}

#[cfg(test)]
mod tests {
    use super::{
        compute_flat_review_rows_sig, matches_hash_number_query, pr_comment_draft_key,
        review_panel_state, ReviewPanelState,
    };
    use cnx_app::github::CodeReviewHost;
    use cnx_app::review::ReviewComment;

    #[test]
    fn review_panel_state_prioritizes_loading_error_empty_then_ready() {
        assert_eq!(review_panel_state(true, true, 2), ReviewPanelState::Loading);
        assert_eq!(review_panel_state(false, true, 2), ReviewPanelState::Error);
        assert_eq!(review_panel_state(false, false, 0), ReviewPanelState::Empty);
        assert_eq!(review_panel_state(false, false, 3), ReviewPanelState::Ready);
    }

    #[test]
    fn hash_number_query_matches_with_or_without_prefix() {
        assert!(matches_hash_number_query(421, ""));
        assert!(matches_hash_number_query(421, "#42"));
        assert!(matches_hash_number_query(421, "421"));
        assert!(!matches_hash_number_query(421, "abc"));
        assert!(!matches_hash_number_query(421, "#99"));
    }

    #[test]
    fn pr_comment_draft_key_namespaces_by_host_workspace_pr_and_line() {
        assert_eq!(
            pr_comment_draft_key(CodeReviewHost::GitHub, " /repo ", 12, "src/lib.rs", 8),
            "gh:/repo:12:src/lib.rs:8"
        );
        assert_eq!(
            pr_comment_draft_key(CodeReviewHost::GitLab, "/repo", 5, "a.rs", 1),
            "gl:/repo:5:a.rs:1"
        );
    }

    #[test]
    fn flat_review_rows_sig_ignores_unrelated_file_comments() {
        let c1 = ReviewComment {
            id: "c1".into(),
            file_path: "src/a.rs".into(),
            line_number: 4,
            line_content: "let x = 1;".into(),
            body: "check".into(),
        };
        let c2 = ReviewComment {
            id: "c2".into(),
            file_path: "src/b.rs".into(),
            line_number: 9,
            line_content: "let y = 2;".into(),
            body: "skip".into(),
        };
        let s1 = compute_flat_review_rows_sig(7, "src/a.rs", std::slice::from_ref(&c1), None);
        let s2 = compute_flat_review_rows_sig(7, "src/a.rs", &[c1, c2], None);
        assert_eq!(s1, s2);
    }
}
