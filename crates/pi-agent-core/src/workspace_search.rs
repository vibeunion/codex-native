use anyhow::{Context, Result};
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMatch {
    pub rel_path: String,
    pub line_number: usize,
    pub line_text: String,
}

const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", ".next", "dist", "build"];
const MAX_SEARCH_FILE_BYTES: u64 = 512 * 1024;

pub fn search_workspace_text(
    workspace: &Path,
    query: &str,
    use_regex: bool,
    case_sensitive: bool,
    path_filter: &str,
    max_matches: usize,
) -> Result<Vec<SearchMatch>> {
    let q = query.trim();
    if q.is_empty() || max_matches == 0 {
        return Ok(Vec::new());
    }
    let path_filter_norm = path_filter.trim().to_lowercase();
    let regex = if use_regex {
        Some(
            RegexBuilder::new(q)
                .case_insensitive(!case_sensitive)
                .build()
                .context("Invalid search regex")?,
        )
    } else {
        None
    };
    let needle_lower = (!case_sensitive && !use_regex).then(|| q.to_lowercase());

    let ignore = crate::workspace_context::load_ignore_rules(workspace);
    let mut stack = vec![workspace.to_path_buf()];
    let mut matches = Vec::new();

    while let Some(dir) = stack.pop() {
        if matches.len() >= max_matches {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            if matches.len() >= max_matches {
                break;
            }
            let Ok(rel) = path.strip_prefix(workspace) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let is_dir = meta.is_dir();
            if is_dir && SKIP_DIRS.contains(&name) {
                continue;
            }
            if ignore.is_ignored(rel, is_dir) {
                continue;
            }
            if is_dir {
                stack.push(path);
                continue;
            }
            if !path_filter_norm.is_empty()
                && !rel_str.to_lowercase().contains(&path_filter_norm)
            {
                continue;
            }
            if meta.len() > MAX_SEARCH_FILE_BYTES {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if bytes.contains(&0) {
                continue;
            }
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            for (idx, line) in text.lines().enumerate() {
                let matched = if let Some(ref re) = regex {
                    re.is_match(line)
                } else if let Some(ref low) = needle_lower {
                    line.to_lowercase().contains(low)
                } else {
                    line.contains(q)
                };
                if matched {
                    matches.push(SearchMatch {
                        rel_path: rel_str.clone(),
                        line_number: idx + 1,
                        line_text: line.trim_end().chars().take(240).collect(),
                    });
                    if matches.len() >= max_matches {
                        break;
                    }
                }
            }
        }
    }
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_search_handles_substring_case_regex_and_path_filter() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("target")).unwrap();
        std::fs::write(
            dir.path().join("src/main.rs"),
            "fn alpha() {}\nfn BetaHandler() {}\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("src/other.txt"),
            "fn BetaHandler documentation\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("target/gen.rs"), "fn alpha() {}\n").unwrap();

        let ci = search_workspace_text(dir.path(), "betahandler", false, false, "", 20).unwrap();
        assert_eq!(ci.len(), 2);

        let rs_only = search_workspace_text(dir.path(), "BetaHandler", false, true, ".rs", 20).unwrap();
        assert_eq!(rs_only.len(), 1);
        assert_eq!(rs_only[0].rel_path, "src/main.rs");
        assert_eq!(rs_only[0].line_number, 2);

        let re_hits = search_workspace_text(dir.path(), r"fn\s+alpha", true, true, "", 20).unwrap();
        assert_eq!(re_hits.len(), 1);
    }
}
