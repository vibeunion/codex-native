//! Inline review comment lifecycle (open / resolved / reopened) and unresolved counters.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewCommentState {
    #[default]
    Open,
    Resolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineReviewComment {
    pub id: String,
    pub file_path: String,
    pub line: usize,
    pub body: String,
    pub state: ReviewCommentState,
}

impl InlineReviewComment {
    pub fn resolve(&mut self) {
        self.state = ReviewCommentState::Resolved;
    }

    pub fn reopen(&mut self) {
        self.state = ReviewCommentState::Open;
    }

    pub fn is_open(&self) -> bool {
        self.state == ReviewCommentState::Open
    }
}

pub fn unresolved_comment_count(comments: &[InlineReviewComment]) -> usize {
    comments.iter().filter(|c| c.is_open()).count()
}

pub fn toggle_comment_resolved(comments: &mut [InlineReviewComment], comment_id: &str) -> bool {
    let Some(item) = comments.iter_mut().find(|c| c.id == comment_id) else {
        return false;
    };
    if item.is_open() {
        item.resolve();
    } else {
        item.reopen();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_reopens_and_counts_unresolved_comments() {
        let mut comments = vec![
            InlineReviewComment {
                id: "c1".into(),
                file_path: "src/lib.rs".into(),
                line: 12,
                body: "Check boundary".into(),
                state: ReviewCommentState::Open,
            },
            InlineReviewComment {
                id: "c2".into(),
                file_path: "src/main.rs".into(),
                line: 40,
                body: "Add test".into(),
                state: ReviewCommentState::Open,
            },
        ];
        assert_eq!(unresolved_comment_count(&comments), 2);
        assert!(toggle_comment_resolved(&mut comments, "c1"));
        assert_eq!(unresolved_comment_count(&comments), 1);
        assert!(toggle_comment_resolved(&mut comments, "c1"));
        assert_eq!(unresolved_comment_count(&comments), 2);
        assert!(!toggle_comment_resolved(&mut comments, "missing"));
    }
}
