//! Review test-file filtering and deterministic diff-hunk batch triage helpers.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HunkCategory {
    TestOnly,
    DocsOrComments,
    FormattingOnly,
    ProductionCode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffHunkSummary {
    pub file_path: String,
    pub hunk_id: String,
    pub added_lines: Vec<String>,
    pub removed_lines: Vec<String>,
}

/// Returns true when a relative file path belongs to common test suites or test fixtures.
pub fn is_test_file_path(rel_path: &str) -> bool {
    let norm = rel_path.trim().replace('\\', "/").to_ascii_lowercase();
    norm.contains("/tests/")
        || norm.starts_with("tests/")
        || norm.contains("/__tests__/")
        || norm.ends_with("_test.rs")
        || norm.ends_with(".test.ts")
        || norm.ends_with(".test.tsx")
        || norm.ends_with(".spec.ts")
        || norm.ends_with(".spec.js")
        || norm.starts_with("test_")
        || norm.contains("/test_")
}

fn is_doc_file(rel_path: &str) -> bool {
    let norm = rel_path.trim().to_ascii_lowercase();
    norm.ends_with(".md") || norm.ends_with(".txt") || norm.ends_with(".rst")
}

/// Classifies a diff hunk to support safe one-click batch acceptance or review triage.
pub fn classify_diff_hunk(hunk: &DiffHunkSummary) -> HunkCategory {
    if is_test_file_path(&hunk.file_path) {
        return HunkCategory::TestOnly;
    }
    if is_doc_file(&hunk.file_path) {
        return HunkCategory::DocsOrComments;
    }
    let add_norm: String = hunk
        .added_lines
        .iter()
        .map(|s| s.split_whitespace().collect::<String>())
        .collect();
    let rem_norm: String = hunk
        .removed_lines
        .iter()
        .map(|s| s.split_whitespace().collect::<String>())
        .collect();
    if !add_norm.is_empty() && add_norm == rem_norm {
        return HunkCategory::FormattingOnly;
    }
    let all_comments = hunk
        .added_lines
        .iter()
        .chain(hunk.removed_lines.iter())
        .all(|l| {
            let t = l.trim();
            t.is_empty()
                || t.starts_with("//")
                || t.starts_with('#')
                || t.starts_with("/*")
                || t.starts_with('*')
        });
    if all_comments && (!hunk.added_lines.is_empty() || !hunk.removed_lines.is_empty()) {
        return HunkCategory::DocsOrComments;
    }
    HunkCategory::ProductionCode
}

/// Returns only hunks belonging to test files.
pub fn filter_test_only_hunks(hunks: &[DiffHunkSummary]) -> Vec<&DiffHunkSummary> {
    hunks
        .iter()
        .filter(|h| is_test_file_path(&h.file_path))
        .collect()
}

/// Partitions hunks into `(auto_triaged_ids, manual_review_ids)` for the selected categories.
pub fn batch_triage_hunks(
    hunks: &[DiffHunkSummary],
    auto_accept_categories: &[HunkCategory],
) -> (Vec<String>, Vec<String>) {
    let mut accepted = Vec::new();
    let mut manual = Vec::new();
    for h in hunks {
        let cat = classify_diff_hunk(h);
        if auto_accept_categories.contains(&cat) {
            accepted.push(h.hunk_id.clone());
        } else {
            manual.push(h.hunk_id.clone());
        }
    }
    (accepted, manual)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_test_docs_formatting_and_production_hunks() {
        let h_test = DiffHunkSummary {
            file_path: "crates/app/tests/smoke.rs".into(),
            hunk_id: "h1".into(),
            added_lines: vec!["assert!(true);".into()],
            removed_lines: vec![],
        };
        let h_fmt = DiffHunkSummary {
            file_path: "src/main.rs".into(),
            hunk_id: "h2".into(),
            added_lines: vec!["let x = 1;".into()],
            removed_lines: vec!["let   x=1;".into()],
        };
        let h_prod = DiffHunkSummary {
            file_path: "src/main.rs".into(),
            hunk_id: "h3".into(),
            added_lines: vec!["return 42;".into()],
            removed_lines: vec!["return 0;".into()],
        };
        let h_doc = DiffHunkSummary {
            file_path: "README.md".into(),
            hunk_id: "h4".into(),
            added_lines: vec!["Updated usage".into()],
            removed_lines: vec![],
        };

        assert_eq!(classify_diff_hunk(&h_test), HunkCategory::TestOnly);
        assert_eq!(classify_diff_hunk(&h_fmt), HunkCategory::FormattingOnly);
        assert_eq!(classify_diff_hunk(&h_prod), HunkCategory::ProductionCode);
        assert_eq!(classify_diff_hunk(&h_doc), HunkCategory::DocsOrComments);

        let all = vec![h_test, h_fmt, h_prod, h_doc];
        assert_eq!(filter_test_only_hunks(&all).len(), 1);
        let (auto_ids, manual_ids) = batch_triage_hunks(
            &all,
            &[HunkCategory::TestOnly, HunkCategory::FormattingOnly],
        );
        assert_eq!(auto_ids, vec!["h1".to_string(), "h2".to_string()]);
        assert_eq!(manual_ids, vec!["h3".to_string(), "h4".to_string()]);
    }
}
