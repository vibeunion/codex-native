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

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        if n.len() > h.len() {
            return false;
        }
        return h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    haystack.to_lowercase().contains(needle_lower)
}

fn read_sorted_dir_entries(dir: &Path) -> Option<Vec<(std::path::PathBuf, bool)>> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut entries: Vec<(std::path::PathBuf, bool)> = rd
        .flatten()
        .filter_map(|e| {
            let ft = e.file_type().ok()?;
            if ft.is_symlink() {
                return None;
            }
            let path = e.path();
            let is_dir = ft.is_dir();
            if is_dir {
                let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if SKIP_DIRS.contains(&name) {
                    return None;
                }
            } else if !ft.is_file() {
                return None;
            }
            Some((path, is_dir))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Some(entries)
}

fn read_text_file_into_buf<'a>(
    path: &Path,
    max_bytes: u64,
    probe: &mut [u8; 8192],
    read_buf: &'a mut Vec<u8>,
    check_full_nul: bool,
) -> Option<&'a str> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let probe_n = file.read(probe).ok()?;
    if probe[..probe_n].contains(&0) {
        return None;
    }
    read_buf.clear();
    read_buf.extend_from_slice(&probe[..probe_n]);
    if probe_n == probe.len() {
        let remaining = max_bytes.saturating_sub(probe_n as u64);
        file.take(remaining).read_to_end(read_buf).ok()?;
        if check_full_nul && read_buf[probe_n..].contains(&0) {
            return None;
        }
    }
    std::str::from_utf8(read_buf).ok()
}

fn count_utf8_lines(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    newlines + usize::from(*bytes.last().unwrap() != b'\n')
}

fn push_top_largest_file(
    top: &mut Vec<LargeFileStat>,
    limit: usize,
    rel_path_fn: impl FnOnce() -> String,
    bytes: u64,
    line_count: usize,
) {
    let cmp_stat = |a_bytes: u64, b_bytes: u64, a_rel: &str, b_rel: &str| {
        b_bytes.cmp(&a_bytes).then_with(|| a_rel.cmp(b_rel))
    };
    if top.len() < limit {
        top.push(LargeFileStat {
            rel_path: rel_path_fn(),
            bytes,
            line_count,
        });
        top.sort_by(|a, b| cmp_stat(a.bytes, b.bytes, &a.rel_path, &b.rel_path));
        return;
    }
    if let Some(last) = top.last() {
        if bytes < last.bytes {
            return;
        }
        let rel_path = rel_path_fn();
        if cmp_stat(bytes, last.bytes, &rel_path, &last.rel_path) == std::cmp::Ordering::Less {
            *top.last_mut().unwrap() = LargeFileStat {
                rel_path,
                bytes,
                line_count,
            };
            top.sort_by(|a, b| cmp_stat(a.bytes, b.bytes, &a.rel_path, &b.rel_path));
        }
    }
}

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
    let mut read_buf = Vec::with_capacity(64 * 1024);
    let mut probe = [0u8; 8192];

    while let Some(dir) = stack.pop() {
        if matches.len() >= max_matches {
            break;
        }
        let Some(entries) = read_sorted_dir_entries(&dir) else {
            continue;
        };
        for (path, is_dir) in entries {
            if matches.len() >= max_matches {
                break;
            }
            let Ok(rel) = path.strip_prefix(workspace) else {
                continue;
            };
            if ignore.is_ignored(rel, is_dir) {
                continue;
            }
            if is_dir {
                stack.push(path);
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if meta.len() > MAX_SEARCH_FILE_BYTES {
                continue;
            }
            let rel_lossy = rel.to_string_lossy();
            let rel_cow: std::borrow::Cow<'_, str> = if rel_lossy.contains('\\') {
                std::borrow::Cow::Owned(rel_lossy.replace('\\', "/"))
            } else {
                rel_lossy
            };
            if !path_filter_norm.is_empty()
                && !contains_ignore_case(rel_cow.as_ref(), &path_filter_norm)
            {
                continue;
            }
            let Some(text) = read_text_file_into_buf(
                &path,
                MAX_SEARCH_FILE_BYTES,
                &mut probe,
                &mut read_buf,
                false,
            ) else {
                continue;
            };
            let file_might_match = if let Some(ref re) = regex {
                re.is_match(text)
            } else if let Some(ref low) = needle_lower {
                contains_ignore_case(text, low)
            } else {
                text.contains(q)
            };
            if !file_might_match {
                continue;
            }
            let mut rel_cached: Option<String> = None;
            for (idx, line) in text.lines().enumerate() {
                let matched = if let Some(ref re) = regex {
                    re.is_match(line)
                } else if let Some(ref low) = needle_lower {
                    contains_ignore_case(line, low)
                } else {
                    line.contains(q)
                };
                if matched {
                    let rel_owned = rel_cached
                        .get_or_insert_with(|| rel_cow.as_ref().to_string())
                        .clone();
                    matches.push(SearchMatch {
                        rel_path: rel_owned,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceFilePreview {
    pub rel_path: String,
    pub match_count: usize,
    pub sample_before: String,
    pub sample_after: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceReport {
    pub files_matched: usize,
    pub total_replacements: usize,
    pub previews: Vec<ReplaceFilePreview>,
}

enum ReplaceEngine {
    LiteralSensitive {
        query: String,
    },
    Regex {
        regex: regex::Regex,
        no_expand: bool,
    },
}

impl ReplaceEngine {
    fn new(query: &str, use_regex: bool, case_sensitive: bool) -> Result<Self> {
        let q = query.trim();
        anyhow::ensure!(!q.is_empty(), "Search query cannot be empty");
        if use_regex {
            let regex = RegexBuilder::new(q)
                .case_insensitive(!case_sensitive)
                .build()
                .context("Invalid search regex")?;
            Ok(Self::Regex {
                regex,
                no_expand: false,
            })
        } else if case_sensitive {
            Ok(Self::LiteralSensitive {
                query: q.to_string(),
            })
        } else {
            let regex = RegexBuilder::new(&regex::escape(q))
                .case_insensitive(true)
                .build()
                .context("Invalid case-insensitive literal pattern")?;
            Ok(Self::Regex {
                regex,
                no_expand: true,
            })
        }
    }

    fn count_matches(&self, text: &str) -> usize {
        match self {
            Self::LiteralSensitive { query } => text.matches(query).count(),
            Self::Regex { regex, .. } => regex.find_iter(text).count(),
        }
    }

    fn replace_all(&self, text: &str, replacement: &str) -> String {
        match self {
            Self::LiteralSensitive { query } => text.replace(query, replacement),
            Self::Regex { regex, no_expand } => {
                if *no_expand {
                    regex
                        .replace_all(text, regex::NoExpand(replacement))
                        .into_owned()
                } else {
                    regex.replace_all(text, replacement).into_owned()
                }
            }
        }
    }
}

fn validate_safe_rel_path(rel_path: &str) -> Result<std::path::PathBuf> {
    let trimmed = rel_path.trim().trim_start_matches("./");
    anyhow::ensure!(!trimmed.is_empty(), "Relative path cannot be empty");
    let candidate = Path::new(trimmed);
    anyhow::ensure!(!candidate.is_absolute(), "Path escapes workspace");
    let mut clean = std::path::PathBuf::new();
    for comp in candidate.components() {
        match comp {
            std::path::Component::Normal(part) => {
                anyhow::ensure!(part != ".git", "Refusing to modify .git");
                clean.push(part);
            }
            std::path::Component::CurDir => {}
            _ => anyhow::bail!("Path escapes workspace"),
        }
    }
    anyhow::ensure!(!clean.as_os_str().is_empty(), "Invalid relative path");
    Ok(clean)
}

fn first_changed_line_sample(
    engine: &ReplaceEngine,
    text: &str,
    replacement: &str,
) -> (String, String) {
    for line in text.lines() {
        if engine.count_matches(line) > 0 {
            let after = engine.replace_all(line, replacement);
            let before_s: String = line.trim().chars().take(200).collect();
            let after_s: String = after.trim().chars().take(200).collect();
            return (before_s, after_s);
        }
    }
    (String::new(), String::new())
}

#[allow(clippy::too_many_arguments)]
fn run_workspace_replace(
    workspace: &Path,
    query: &str,
    replacement: &str,
    use_regex: bool,
    case_sensitive: bool,
    path_filter: &str,
    only_rel_path: Option<&str>,
    apply_changes: bool,
    max_files: usize,
) -> Result<ReplaceReport> {
    if query.trim().is_empty() || max_files == 0 {
        return Ok(ReplaceReport::default());
    }
    let engine = ReplaceEngine::new(query, use_regex, case_sensitive)?;
    let root = std::fs::canonicalize(workspace).context("Invalid workspace root")?;
    let mut report = ReplaceReport::default();

    if let Some(target_rel) = only_rel_path {
        let clean = validate_safe_rel_path(target_rel)?;
        let full = workspace.join(&clean);
        let meta = std::fs::symlink_metadata(&full).context("Target file not found")?;
        anyhow::ensure!(!meta.file_type().is_symlink(), "Refusing to modify symlink");
        anyhow::ensure!(meta.is_file(), "Target is not a file");
        anyhow::ensure!(
            meta.len() <= MAX_SEARCH_FILE_BYTES,
            "Target file exceeds 512KB limit"
        );
        let canon = std::fs::canonicalize(&full)?;
        anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
        let bytes = std::fs::read(&canon)?;
        let head_len = bytes.len().min(8192);
        anyhow::ensure!(
            !bytes[..head_len].contains(&0),
            "Refusing to modify binary file"
        );
        let text = String::from_utf8(bytes).context("Target file is not valid UTF-8")?;
        let count = engine.count_matches(&text);
        if count > 0 {
            let (sample_before, sample_after) =
                first_changed_line_sample(&engine, &text, replacement);
            if apply_changes {
                let updated = engine.replace_all(&text, replacement);
                std::fs::write(&canon, updated)?;
            }
            report.files_matched = 1;
            report.total_replacements = count;
            report.previews.push(ReplaceFilePreview {
                rel_path: clean.to_string_lossy().replace('\\', "/"),
                match_count: count,
                sample_before,
                sample_after,
            });
        }
        return Ok(report);
    }

    let path_filter_norm = path_filter.trim().to_lowercase();
    let ignore = crate::workspace_context::load_ignore_rules(workspace);
    let mut stack = vec![workspace.to_path_buf()];
    let mut read_buf = Vec::with_capacity(64 * 1024);
    let mut probe = [0u8; 8192];

    while let Some(dir) = stack.pop() {
        if report.files_matched >= max_files {
            break;
        }
        let Some(entries) = read_sorted_dir_entries(&dir) else {
            continue;
        };
        for (path, is_dir) in entries {
            if report.files_matched >= max_files {
                break;
            }
            let Ok(rel) = path.strip_prefix(workspace) else {
                continue;
            };
            if ignore.is_ignored(rel, is_dir) {
                continue;
            }
            if is_dir {
                stack.push(path);
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if meta.len() > MAX_SEARCH_FILE_BYTES {
                continue;
            }
            let rel_lossy = rel.to_string_lossy();
            let rel_cow: std::borrow::Cow<'_, str> = if rel_lossy.contains('\\') {
                std::borrow::Cow::Owned(rel_lossy.replace('\\', "/"))
            } else {
                rel_lossy
            };
            if !path_filter_norm.is_empty()
                && !contains_ignore_case(rel_cow.as_ref(), &path_filter_norm)
            {
                continue;
            }
            let Some(text) = read_text_file_into_buf(
                &path,
                MAX_SEARCH_FILE_BYTES,
                &mut probe,
                &mut read_buf,
                false,
            ) else {
                continue;
            };
            let count = engine.count_matches(text);
            if count == 0 {
                continue;
            }
            if apply_changes {
                let canon = std::fs::canonicalize(&path)?;
                if !canon.starts_with(&root) {
                    continue;
                }
                let updated = engine.replace_all(text, replacement);
                std::fs::write(&canon, updated)?;
            }
            report.files_matched += 1;
            report.total_replacements += count;
            if report.previews.len() < 80 {
                let (sample_before, sample_after) =
                    first_changed_line_sample(&engine, text, replacement);
                report.previews.push(ReplaceFilePreview {
                    rel_path: rel_cow.into_owned(),
                    match_count: count,
                    sample_before,
                    sample_after,
                });
            }
        }
    }
    Ok(report)
}

pub fn preview_workspace_replace(
    workspace: &Path,
    query: &str,
    replacement: &str,
    use_regex: bool,
    case_sensitive: bool,
    path_filter: &str,
    max_files: usize,
) -> Result<ReplaceReport> {
    run_workspace_replace(
        workspace,
        query,
        replacement,
        use_regex,
        case_sensitive,
        path_filter,
        None,
        false,
        max_files,
    )
}

pub fn apply_workspace_replace(
    workspace: &Path,
    query: &str,
    replacement: &str,
    use_regex: bool,
    case_sensitive: bool,
    path_filter: &str,
    only_rel_path: Option<&str>,
) -> Result<ReplaceReport> {
    run_workspace_replace(
        workspace,
        query,
        replacement,
        use_regex,
        case_sensitive,
        path_filter,
        only_rel_path,
        true,
        500,
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageStat {
    pub ext: String,
    pub file_count: usize,
    pub line_count: usize,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LargeFileStat {
    pub rel_path: String,
    pub bytes: u64,
    pub line_count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCodeStats {
    pub total_files: usize,
    pub total_lines: usize,
    pub total_bytes: u64,
    pub languages: Vec<LanguageStat>,
    pub largest_files: Vec<LargeFileStat>,
    pub truncated: bool,
}

pub fn analyze_workspace_stats(workspace: &Path, max_files: usize) -> Result<WorkspaceCodeStats> {
    use std::collections::HashMap;

    let mut stats = WorkspaceCodeStats::default();
    if max_files == 0 {
        return Ok(stats);
    }
    const TOP_LARGEST: usize = 10;
    const MAX_STATS_FILE_BYTES: u64 = 1024 * 1024;
    let ignore = crate::workspace_context::load_ignore_rules(workspace);
    let mut stack = vec![workspace.to_path_buf()];
    let mut by_ext: HashMap<String, (usize, usize, u64)> = HashMap::new();
    let mut largest_files: Vec<LargeFileStat> = Vec::with_capacity(TOP_LARGEST);
    let mut read_buf = Vec::with_capacity(64 * 1024);
    let mut probe = [0u8; 8192];

    while let Some(dir) = stack.pop() {
        let Some(entries) = read_sorted_dir_entries(&dir) else {
            continue;
        };
        for (path, is_dir) in entries {
            let Ok(rel) = path.strip_prefix(workspace) else {
                continue;
            };
            if ignore.is_ignored(rel, is_dir) {
                continue;
            }
            if is_dir {
                stack.push(path);
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if stats.total_files >= max_files {
                stats.truncated = true;
                break;
            }
            let bytes_len = meta.len();
            stats.total_files += 1;
            stats.total_bytes = stats.total_bytes.saturating_add(bytes_len);

            let line_count = if bytes_len <= MAX_STATS_FILE_BYTES {
                read_text_file_into_buf(
                    &path,
                    MAX_STATS_FILE_BYTES,
                    &mut probe,
                    &mut read_buf,
                    true,
                )
                .map(|text| count_utf8_lines(text.as_bytes()))
                .unwrap_or(0)
            } else {
                0
            };
            stats.total_lines = stats.total_lines.saturating_add(line_count);

            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "no-ext".to_string());
            let entry = by_ext.entry(ext).or_insert((0, 0, 0));
            entry.0 += 1;
            entry.1 = entry.1.saturating_add(line_count);
            entry.2 = entry.2.saturating_add(bytes_len);

            push_top_largest_file(
                &mut largest_files,
                TOP_LARGEST,
                || rel.to_string_lossy().replace('\\', "/"),
                bytes_len,
                line_count,
            );
        }
        if stats.truncated {
            break;
        }
    }

    let mut langs: Vec<LanguageStat> = by_ext
        .into_iter()
        .map(|(ext, (file_count, line_count, bytes))| LanguageStat {
            ext,
            file_count,
            line_count,
            bytes,
        })
        .collect();
    langs.sort_by(|a, b| {
        b.line_count
            .cmp(&a.line_count)
            .then_with(|| b.bytes.cmp(&a.bytes))
            .then_with(|| a.ext.cmp(&b.ext))
    });
    langs.truncate(12);
    stats.languages = langs;
    stats.largest_files = largest_files;

    Ok(stats)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceTodoItem {
    pub tag: String,
    pub rel_path: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceTodoReport {
    pub items: Vec<WorkspaceTodoItem>,
    pub files_scanned: usize,
    pub truncated: bool,
}

fn find_todo_tag_in_line(line: &str) -> Option<&'static str> {
    const TAGS: [&str; 5] = ["FIXME", "TODO", "HACK", "BUG", "XXX"];
    for tag in TAGS {
        let mut offset = 0usize;
        while let Some(pos) = line[offset..].find(tag) {
            let abs = offset + pos;
            let prev_ok = abs == 0
                || line[..abs]
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_ascii_alphanumeric() && c != '_');
            let after = &line[abs + tag.len()..];
            let next_ok = after
                .chars()
                .next()
                .is_some_and(|c| c == ':' || c == '(' || c.is_whitespace());
            if prev_ok && next_ok {
                return Some(tag);
            }
            offset = abs + tag.len();
        }
    }
    None
}

fn bytes_may_contain_todo_tag(bytes: &[u8]) -> bool {
    let len = bytes.len();
    let mut i = 0usize;
    while i + 3 <= len {
        match bytes[i] {
            b'T' if bytes[i..].starts_with(b"TODO") => return true,
            b'F' if bytes[i..].starts_with(b"FIXME") => return true,
            b'H' if bytes[i..].starts_with(b"HACK") => return true,
            b'B' if bytes[i..].starts_with(b"BUG") => return true,
            b'X' if bytes[i..].starts_with(b"XXX") => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

pub fn scan_workspace_todos(workspace: &Path, max_items: usize) -> Result<WorkspaceTodoReport> {
    let mut report = WorkspaceTodoReport::default();
    let limit = max_items.max(1);
    let ignore = crate::workspace_context::load_ignore_rules(workspace);
    let mut stack = vec![workspace.to_path_buf()];
    let mut read_buf = Vec::with_capacity(64 * 1024);
    let mut probe = [0u8; 8192];

    while let Some(dir) = stack.pop() {
        let Some(entries) = read_sorted_dir_entries(&dir) else {
            continue;
        };
        for (path, is_dir) in entries {
            let Ok(rel) = path.strip_prefix(workspace) else {
                continue;
            };
            if ignore.is_ignored(rel, is_dir) {
                continue;
            }
            if is_dir {
                stack.push(path);
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if meta.len() > MAX_SEARCH_FILE_BYTES {
                continue;
            }
            let Some(text) = read_text_file_into_buf(
                &path,
                MAX_SEARCH_FILE_BYTES,
                &mut probe,
                &mut read_buf,
                false,
            ) else {
                continue;
            };
            report.files_scanned += 1;
            if !bytes_may_contain_todo_tag(text.as_bytes()) {
                continue;
            }
            let mut rel_str: Option<String> = None;
            for (idx, line) in text.lines().enumerate() {
                if let Some(tag) = find_todo_tag_in_line(line) {
                    let rel_cached = rel_str
                        .get_or_insert_with(|| rel.to_string_lossy().replace('\\', "/"))
                        .clone();
                    let trimmed: String = line.trim().chars().take(160).collect();
                    report.items.push(WorkspaceTodoItem {
                        tag: tag.to_string(),
                        rel_path: rel_cached,
                        line: idx + 1,
                        text: trimmed,
                    });
                    if report.items.len() >= limit {
                        report.truncated = true;
                        break;
                    }
                }
            }
            if report.truncated {
                break;
            }
        }
        if report.truncated {
            break;
        }
    }

    Ok(report)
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

        let rs_only =
            search_workspace_text(dir.path(), "BetaHandler", false, true, ".rs", 20).unwrap();
        assert_eq!(rs_only.len(), 1);
        assert_eq!(rs_only[0].rel_path, "src/main.rs");
        assert_eq!(rs_only[0].line_number, 2);

        let re_hits = search_workspace_text(dir.path(), r"fn\s+alpha", true, true, "", 20).unwrap();
        assert_eq!(re_hits.len(), 1);
    }

    #[test]
    fn workspace_replace_supports_dry_run_single_file_case_insensitive_and_regex() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/a.rs"),
            "let foo_bar = 1;\nlet FOO_BAR = 2;\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("src/b.rs"),
            "let foo_bar = 3;\nfn call_v1(x) {}\n",
        )
        .unwrap();

        // Dry-run does not modify disk
        let dry = preview_workspace_replace(dir.path(), "foo_bar", "$1_baz", false, false, "", 20)
            .unwrap();
        assert_eq!(dry.files_matched, 2);
        assert_eq!(dry.total_replacements, 3);
        assert!(std::fs::read_to_string(dir.path().join("src/a.rs"))
            .unwrap()
            .contains("foo_bar"));

        // Single-file case-insensitive literal keeps `$1` verbatim and leaves b.rs untouched
        let one = apply_workspace_replace(
            dir.path(),
            "foo_bar",
            "$1_baz",
            false,
            false,
            "",
            Some("src/a.rs"),
        )
        .unwrap();
        assert_eq!(one.files_matched, 1);
        assert_eq!(one.total_replacements, 2);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("src/a.rs")).unwrap(),
            "let $1_baz = 1;\nlet $1_baz = 2;\n"
        );
        assert!(std::fs::read_to_string(dir.path().join("src/b.rs"))
            .unwrap()
            .contains("foo_bar"));

        // Regex capture group replacement
        let re_rep = apply_workspace_replace(
            dir.path(),
            r"call_v(\d+)\((\w+)\)",
            "invoke($2, $1)",
            true,
            true,
            ".rs",
            None,
        )
        .unwrap();
        assert_eq!(re_rep.files_matched, 1);
        assert!(std::fs::read_to_string(dir.path().join("src/b.rs"))
            .unwrap()
            .contains("fn invoke(x, 1) {}"));

        // Path traversal rejected
        assert!(
            apply_workspace_replace(dir.path(), "a", "b", false, true, "", Some("../evil.rs"))
                .is_err()
        );

        std::fs::write(dir.path().join("src/binary.bin"), b"\x00\x01foo_bar\x02").unwrap();
        let bin_hits =
            search_workspace_text(dir.path(), "FOO_BAR", false, false, "bin", 20).unwrap();
        assert!(bin_hits.is_empty());
        let dry_bin =
            preview_workspace_replace(dir.path(), "FOO_BAR", "baz", false, false, "bin", 100)
                .unwrap();
        assert_eq!(dry_bin.files_matched, 0);
    }

    #[test]
    fn workspace_stats_aggregates_languages_and_largest_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("target")).unwrap();
        std::fs::write(dir.path().join("src/main.rs"), "a\nb\nc\nd\n").unwrap();
        std::fs::write(dir.path().join("src/app.ts"), "const x = 1;\n").unwrap();
        std::fs::write(dir.path().join("target/ignored.rs"), "1\n2\n3\n4\n5\n").unwrap();

        let stats = analyze_workspace_stats(dir.path(), 100).unwrap();
        assert_eq!(stats.total_files, 2);
        assert_eq!(stats.total_lines, 5);
        assert_eq!(stats.languages[0].ext, "rs");
        assert_eq!(stats.languages[0].line_count, 4);
        assert_eq!(stats.largest_files[0].rel_path, "src/app.ts");
    }

    #[test]
    fn workspace_todo_scanner_finds_tags_and_skips_ignored_dirs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("target")).unwrap();
        std::fs::write(
            dir.path().join("src/lib.rs"),
            "// TODO: add tests\n// FIXME(auth): check token expiry\nlet MYTODO = 1;\n// HACK: fallback\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("target/out.rs"), "// TODO: skip me\n").unwrap();

        let report = scan_workspace_todos(dir.path(), 50).unwrap();
        assert_eq!(report.files_scanned, 1);
        assert!(!report.truncated);
        assert_eq!(report.items.len(), 3);
        assert_eq!(report.items[0].tag, "TODO");
        assert_eq!(report.items[0].line, 1);
        assert_eq!(report.items[1].tag, "FIXME");
        assert_eq!(report.items[1].line, 2);
        assert_eq!(report.items[2].tag, "HACK");
        assert_eq!(report.items[2].line, 4);
    }

    #[test]
    fn scan_workspace_todos_skips_binaries_and_finds_tags() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/clean.rs"),
            "pub fn clean() -> i32 { 42 }\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("src/blob.bin"), b"\x00\x01TODO: binary\x00").unwrap();
        std::fs::write(
            dir.path().join("src/notes.rs"),
            "// BUG: race condition\n// XXX check lock\n",
        )
        .unwrap();

        let report = scan_workspace_todos(dir.path(), 20).unwrap();
        assert_eq!(report.files_scanned, 2);
        assert_eq!(report.items.len(), 2);
        assert_eq!(report.items[0].rel_path, "src/notes.rs");
        assert_eq!(report.items[0].tag, "BUG");
        assert_eq!(report.items[0].line, 1);
        assert_eq!(report.items[1].tag, "XXX");
        assert_eq!(report.items[1].line, 2);
    }

    #[test]
    fn stats_top_largest_and_search_skip_binaries_and_match_line_count() {
        for sample in ["", "\n", "a", "a\n", "a\nb", "a\nb\n", "a\r\nb\r\n"] {
            assert_eq!(count_utf8_lines(sample.as_bytes()), sample.lines().count());
        }

        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        for i in 0..14 {
            let body = "x\n".repeat((i + 1) * 10);
            std::fs::write(dir.path().join(format!("src/f{i:02}.rs")), body).unwrap();
        }
        std::fs::write(dir.path().join("src/bin.dat"), b"foo\0needle\0bar").unwrap();

        let stats = analyze_workspace_stats(dir.path(), 100).unwrap();
        assert_eq!(stats.largest_files.len(), 10);
        assert_eq!(stats.largest_files[0].rel_path, "src/f13.rs");
        assert_eq!(stats.largest_files[9].rel_path, "src/f04.rs");

        let hits = search_workspace_text(dir.path(), "needle", false, false, "", 20).unwrap();
        assert!(hits.is_empty());
    }
}
