use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveMention<'a> {
    Skill { token_start: usize, query: &'a str },
    File { token_start: usize, query: &'a str },
}

/// Extracts an active `$skill` or `@file` mention from the trailing whitespace-delimited token.
pub(crate) fn extract_active_mention(input: &str) -> Option<ActiveMention<'_>> {
    if super::slash_commands::extract_active_slash_query(input).is_some() {
        return None;
    }

    let token_start = input
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map(|(idx, ch)| idx + ch.len_utf8())
        .unwrap_or(0);

    let token = &input[token_start..];
    if let Some(query) = token.strip_prefix('$') {
        return Some(ActiveMention::Skill { token_start, query });
    }
    if let Some(query) = token.strip_prefix('@') {
        return Some(ActiveMention::File { token_start, query });
    }
    None
}

/// Strips the active mention token beginning at `token_start`, keeping clean spacing
/// before any preceding text.
pub(crate) fn strip_active_mention(input: &str, token_start: usize) -> String {
    let prefix = input.get(..token_start).unwrap_or("");
    if token_start == 0 {
        return String::new();
    }
    let trimmed = prefix.trim_end();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed} ")
    }
}

fn score_fuzzy_match(text: &str, query: &str) -> Option<usize> {
    let text_lower = text.to_lowercase();
    let query_lower = query.trim().to_lowercase();
    if query_lower.is_empty() {
        return Some(0);
    }
    if text_lower.starts_with(&query_lower) {
        return Some(text_lower.len() - query_lower.len());
    }
    if let Some(idx) = text_lower.find(&query_lower) {
        return Some(100 + idx);
    }
    let mut score = 200usize;
    let mut search_from = 0usize;
    for ch in query_lower.chars() {
        let found = text_lower[search_from..].find(ch)?;
        score += found;
        search_from += found + ch.len_utf8();
    }
    Some(score + text_lower.len().saturating_sub(query_lower.len()))
}

pub(crate) fn filter_skills<'a>(
    skills: &'a [pi_agent_core::Skill],
    query: &str,
) -> Vec<&'a pi_agent_core::Skill> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return skills.iter().take(8).collect();
    }
    let mut scored: Vec<(usize, &'a pi_agent_core::Skill)> = skills
        .iter()
        .filter_map(|skill| {
            let best = [
                (skill.id.as_str(), 0usize),
                (skill.name.as_str(), 10usize),
                (skill.name_en.as_str(), 10usize),
                (skill.description.as_str(), 80usize),
                (skill.description_en.as_str(), 80usize),
            ]
            .into_iter()
            .filter_map(|(candidate, weight)| {
                score_fuzzy_match(candidate, &normalized).map(|s| s + weight)
            })
            .min()?;
            Some((best, skill))
        })
        .collect();
    scored.sort_by(|(a_score, a), (b_score, b)| {
        a_score
            .cmp(b_score)
            .then_with(|| a.id.len().cmp(&b.id.len()))
            .then_with(|| a.id.cmp(&b.id))
    });
    scored.into_iter().take(8).map(|(_, skill)| skill).collect()
}

pub(crate) fn collect_workspace_files(workspace_dir: &Path, max_files: usize) -> Vec<String> {
    let ignore = pi_agent_core::workspace_context::load_ignore_rules(workspace_dir);
    let mut files = Vec::new();
    let mut stack: Vec<PathBuf> = vec![workspace_dir.to_path_buf()];

    while let Some(dir) = stack.pop() {
        if files.len() >= max_files {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .collect();
        children.sort();
        for path in children.into_iter().rev() {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') || matches!(name, "target" | "node_modules" | "dist") {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let rel = path.strip_prefix(workspace_dir).unwrap_or(&path);
            let is_dir = meta.is_dir();
            if ignore.is_ignored(rel, is_dir) {
                continue;
            }
            if is_dir {
                stack.push(path);
            } else if meta.is_file() {
                files.push(rel.to_string_lossy().replace('\\', "/"));
                if files.len() >= max_files {
                    break;
                }
            }
        }
    }

    files.sort();
    files
}

pub(crate) fn filter_workspace_files<'a>(files: &'a [String], query: &str) -> Vec<&'a str> {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return files.iter().map(String::as_str).take(8).collect();
    }
    let mut scored: Vec<(usize, &'a str)> = files
        .iter()
        .filter_map(|path| {
            let basename = path.rsplit('/').next().unwrap_or(path.as_str());
            let base_score = score_fuzzy_match(basename, &normalized);
            let path_score = score_fuzzy_match(path, &normalized).map(|s| s + 50);
            let best = match (base_score, path_score) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => return None,
            };
            Some((best, path.as_str()))
        })
        .collect();
    scored.sort_by(|(a_score, a), (b_score, b)| {
        a_score
            .cmp(b_score)
            .then_with(|| a.len().cmp(&b.len()))
            .then_with(|| a.cmp(b))
    });
    scored.into_iter().take(8).map(|(_, path)| path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_active_mention_recognizes_skill_and_file_tokens() {
        assert_eq!(
            extract_active_mention("$"),
            Some(ActiveMention::Skill {
                token_start: 0,
                query: ""
            })
        );
        assert_eq!(
            extract_active_mention("analyze sales with $office"),
            Some(ActiveMention::Skill {
                token_start: 19,
                query: "office"
            })
        );
        assert_eq!(
            extract_active_mention("please inspect @src/main"),
            Some(ActiveMention::File {
                token_start: 15,
                query: "src/main"
            })
        );
        assert_eq!(
            extract_active_mention("line1\n@Cargo"),
            Some(ActiveMention::File {
                token_start: 6,
                query: "Cargo"
            })
        );

        // Mid-word or separated by whitespace or leading slash command should not trigger
        assert_eq!(extract_active_mention("user@example.com"), None);
        assert_eq!(extract_active_mention("foo$bar"), None);
        assert_eq!(extract_active_mention("$ git status"), None);
        assert_eq!(extract_active_mention("@foo bar"), None);
        assert_eq!(extract_active_mention("/help"), None);
    }

    #[test]
    fn strip_active_mention_preserves_preceding_text_cleanly() {
        assert_eq!(strip_active_mention("$office", 0), "");
        assert_eq!(strip_active_mention("check $office", 6), "check ");
        assert_eq!(strip_active_mention("hello   @main.rs", 8), "hello ");
    }

    #[test]
    fn filter_skills_ranks_prefix_matches_first() {
        let registry = pi_agent_core::SkillRegistry::with_builtin_skills();
        let results = filter_skills(registry.all(), "office");
        assert!(!results.is_empty());
        assert!(results.iter().all(|s| {
            s.id.to_lowercase().contains("office")
                || s.name.to_lowercase().contains("office")
                || s.name_en.to_lowercase().contains("office")
                || s.description.to_lowercase().contains("office")
                || s.description_en.to_lowercase().contains("office")
        }));
        assert!(results[0].id.starts_with("office"));
    }

    #[test]
    fn collect_and_filter_workspace_files_skips_ignored_and_prefers_basename() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("target")).unwrap();
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]").unwrap();
        std::fs::write(dir.path().join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(dir.path().join("src/main_helper.rs"), "").unwrap();
        std::fs::write(dir.path().join("target/ignored.rs"), "").unwrap();
        std::fs::write(dir.path().join(".git/config"), "").unwrap();

        let files = collect_workspace_files(dir.path(), 100);
        assert_eq!(
            files,
            vec!["Cargo.toml", "src/main.rs", "src/main_helper.rs"]
        );

        let matched = filter_workspace_files(&files, "main");
        assert_eq!(matched[0], "src/main.rs");
        assert!(matched.contains(&"src/main_helper.rs"));
    }
}
