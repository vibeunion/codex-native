use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeBlockDiffPreview {
    pub rel_path: String,
    pub is_new_file: bool,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub diff_excerpt: String,
}

pub fn preview_code_block_diff(
    workspace: &Path,
    rel_path: &str,
    new_content: &str,
) -> anyhow::Result<CodeBlockDiffPreview> {
    let clean = validate_safe_rel_path(rel_path)?;
    let root = std::fs::canonicalize(workspace)?;
    let target = workspace.join(&clean);
    let clean_str = clean.to_string_lossy().replace('\\', "/");

    if !target.exists() {
        let new_lines: Vec<&str> = new_content.lines().collect();
        let mut excerpt = vec![
            "--- /dev/null".to_string(),
            format!("+++ b/{clean_str}"),
            format!("@@ -0,0 +1,{} @@", new_lines.len()),
        ];
        for l in new_lines.iter().take(50) {
            excerpt.push(format!("+ {l}"));
        }
        if new_lines.len() > 50 {
            excerpt.push(format!("... (+{} more lines)", new_lines.len() - 50));
        }
        return Ok(CodeBlockDiffPreview {
            rel_path: clean_str,
            is_new_file: true,
            added_lines: new_lines.len(),
            removed_lines: 0,
            diff_excerpt: excerpt.join("\n"),
        });
    }

    let canon = std::fs::canonicalize(&target)?;
    anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
    let old_text = std::fs::read_to_string(&canon)?;
    let old_lines: Vec<&str> = old_text.lines().collect();
    let new_lines: Vec<&str> = new_content.lines().collect();

    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut old_end = old_lines.len();
    let mut new_end = new_lines.len();
    while old_end > prefix && new_end > prefix && old_lines[old_end - 1] == new_lines[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }

    let removed_lines = old_end.saturating_sub(prefix);
    let added_lines = new_end.saturating_sub(prefix);
    let mut excerpt = vec![
        format!("--- a/{clean_str}"),
        format!("+++ b/{clean_str}"),
        format!(
            "@@ -{},{} +{},{} @@",
            prefix + 1,
            removed_lines,
            prefix + 1,
            added_lines
        ),
    ];
    if prefix > 0 {
        excerpt.push(format!("  {}", old_lines[prefix - 1]));
    }
    let mut body_count = 0usize;
    for l in &old_lines[prefix..old_end] {
        if body_count >= 50 {
            excerpt.push("... (truncated)".to_string());
            break;
        }
        excerpt.push(format!("- {l}"));
        body_count += 1;
    }
    for l in &new_lines[prefix..new_end] {
        if body_count >= 55 {
            if !excerpt.last().is_some_and(|x| x.contains("truncated")) {
                excerpt.push("... (truncated)".to_string());
            }
            break;
        }
        excerpt.push(format!("+ {l}"));
        body_count += 1;
    }
    if old_end < old_lines.len() {
        excerpt.push(format!("  {}", old_lines[old_end]));
    }

    Ok(CodeBlockDiffPreview {
        rel_path: clean_str,
        is_new_file: false,
        added_lines,
        removed_lines,
        diff_excerpt: excerpt.join("\n"),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSymbolItem {
    pub kind: String,
    pub name: String,
    pub line: usize,
}

fn take_ident(s: &str) -> String {
    s.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
        .collect()
}

pub fn extract_file_symbol_outline(content: &str, rel_path: &str) -> Vec<FileSymbolItem> {
    let lower = rel_path.to_ascii_lowercase();
    let is_py = lower.ends_with(".py") || lower.ends_with(".pyw");
    let is_go = lower.ends_with(".go");
    let is_js = lower.ends_with(".ts")
        || lower.ends_with(".tsx")
        || lower.ends_with(".js")
        || lower.ends_with(".jsx")
        || lower.ends_with(".mjs");
    let is_rust = lower.ends_with(".rs");

    let mut out = Vec::new();
    for (idx, raw) in content.lines().enumerate() {
        if out.len() >= 120 {
            break;
        }
        let mut s = raw.trim_start();
        if s.is_empty()
            || s.starts_with("//")
            || s.starts_with('#')
            || s.starts_with("/*")
            || s.starts_with('*')
        {
            continue;
        }

        if is_rust || (!is_py && !is_go && !is_js) {
            if let Some(after) = s.strip_prefix("pub(") {
                if let Some(c) = after.find(')') {
                    s = after[c + 1..].trim_start();
                }
            }
            for vis in ["pub ", "async ", "unsafe ", "const ", "default "] {
                if let Some(r) = s.strip_prefix(vis) {
                    s = r.trim_start();
                }
            }
            for (kw, kind) in [
                ("fn ", "fn"),
                ("struct ", "struct"),
                ("enum ", "enum"),
                ("trait ", "trait"),
                ("mod ", "mod"),
                ("impl ", "impl"),
                ("type ", "type"),
            ] {
                if let Some(rest) = s.strip_prefix(kw) {
                    let rest = rest.trim_start();
                    let name = if kind == "impl" {
                        rest.split('{')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .chars()
                            .take(40)
                            .collect()
                    } else {
                        take_ident(rest)
                    };
                    if !name.is_empty() {
                        out.push(FileSymbolItem {
                            kind: kind.to_string(),
                            name,
                            line: idx + 1,
                        });
                    }
                    break;
                }
            }
        }

        if is_js {
            for pref in ["export default ", "export ", "async "] {
                if let Some(r) = s.strip_prefix(pref) {
                    s = r.trim_start();
                }
            }
            let mut matched = false;
            for (kw, kind) in [
                ("function ", "fn"),
                ("class ", "class"),
                ("interface ", "interface"),
                ("type ", "type"),
                ("enum ", "enum"),
            ] {
                if let Some(rest) = s.strip_prefix(kw) {
                    let name = take_ident(rest.trim_start());
                    if !name.is_empty() {
                        out.push(FileSymbolItem {
                            kind: kind.to_string(),
                            name,
                            line: idx + 1,
                        });
                    }
                    matched = true;
                    break;
                }
            }
            if !matched && s.starts_with("const ") {
                if let Some((lhs, rhs)) = s["const ".len()..].split_once('=') {
                    let rhs_t = rhs.trim_start();
                    if rhs_t.starts_with('(') || rhs_t.starts_with("async ") || rhs_t.contains("=>")
                    {
                        let name = take_ident(lhs.trim());
                        if !name.is_empty() {
                            out.push(FileSymbolItem {
                                kind: "fn".to_string(),
                                name,
                                line: idx + 1,
                            });
                        }
                    }
                }
            }
        }

        if is_py {
            if let Some(r) = s.strip_prefix("async ") {
                s = r.trim_start();
            }
            for (kw, kind) in [("def ", "def"), ("class ", "class")] {
                if let Some(rest) = s.strip_prefix(kw) {
                    let name = take_ident(rest.trim_start());
                    if !name.is_empty() {
                        out.push(FileSymbolItem {
                            kind: kind.to_string(),
                            name,
                            line: idx + 1,
                        });
                    }
                    break;
                }
            }
        }

        if is_go {
            if let Some(rest) = s.strip_prefix("func ") {
                let mut r = rest.trim_start();
                if r.starts_with('(') {
                    if let Some(c) = r.find(')') {
                        r = r[c + 1..].trim_start();
                    }
                }
                let name = take_ident(r);
                if !name.is_empty() {
                    out.push(FileSymbolItem {
                        kind: "func".to_string(),
                        name,
                        line: idx + 1,
                    });
                }
            } else if let Some(rest) = s.strip_prefix("type ") {
                let name = take_ident(rest.trim_start());
                if !name.is_empty() {
                    out.push(FileSymbolItem {
                        kind: "type".to_string(),
                        name,
                        line: idx + 1,
                    });
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedFileTest {
    pub name: String,
    pub line: usize,
    pub runner: &'static str,
    pub command: String,
}

fn extract_js_test_title(trimmed: &str) -> Option<String> {
    let rest = trimmed
        .strip_prefix("test(")
        .or_else(|| trimmed.strip_prefix("it("))
        .or_else(|| trimmed.strip_prefix("test.only("))
        .or_else(|| trimmed.strip_prefix("it.only("))
        .or_else(|| trimmed.strip_prefix("test ."))?;
    let r = rest.trim_start();
    let quote = r.chars().next()?;
    if !matches!(quote, '"' | '\'' | '`') {
        return None;
    }
    let after_open = &r[quote.len_utf8()..];
    let mut title = String::new();
    let mut escaped = false;
    for ch in after_open.chars() {
        if escaped {
            title.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            return (!title.trim().is_empty()).then_some(title);
        }
        title.push(ch);
    }
    None
}

fn parse_ident_after(s: &str, keyword: &str) -> Option<String> {
    let idx = s.find(keyword)?;
    let rest = s[idx + keyword.len()..].trim_start();
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

fn sh_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn detect_file_tests(workspace: &Path, rel_path: &str, content: &str) -> Vec<DetectedFileTest> {
    let clean_rel = rel_path.trim().replace('\\', "/");
    if clean_rel.is_empty()
        || clean_rel.starts_with('-')
        || clean_rel.contains('\0')
        || clean_rel.contains('\r')
        || clean_rel.contains('\n')
    {
        return Vec::new();
    }
    let lower = clean_rel.to_ascii_lowercase();
    let mut out = Vec::new();

    if lower.ends_with(".rs") {
        let lines: Vec<&str> = content.lines().collect();
        let pkg_name = clean_rel
            .strip_prefix("crates/")
            .and_then(|rest| rest.split('/').next())
            .filter(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            });
        for (idx, raw) in lines.iter().enumerate() {
            let tr = raw.trim();
            let is_test_attr = tr == "#[test]"
                || tr == "#[tokio::test]"
                || tr.starts_with("#[tokio::test(")
                || tr == "#[gpui::test]"
                || tr.starts_with("#[gpui::test(");
            if !is_test_attr {
                continue;
            }
            for off in 1..=6 {
                let Some(cand) = lines.get(idx + off) else {
                    break;
                };
                let ct = cand.trim();
                if ct.is_empty() || ct.starts_with('#') || ct.starts_with("//") {
                    continue;
                }
                if let Some(fn_name) = parse_ident_after(ct, "fn ") {
                    let cmd = if let Some(pkg) = pkg_name {
                        format!("cargo test -p {pkg} {fn_name} -- --nocapture")
                    } else {
                        format!("cargo test {fn_name} -- --nocapture")
                    };
                    out.push(DetectedFileTest {
                        name: fn_name,
                        line: idx + off + 1,
                        runner: "cargo",
                        command: cmd,
                    });
                }
                break;
            }
            if out.len() >= 60 {
                break;
            }
        }
    } else if lower.ends_with(".ts")
        || lower.ends_with(".tsx")
        || lower.ends_with(".js")
        || lower.ends_with(".jsx")
        || lower.ends_with(".mjs")
    {
        let mut uses_vitest: Option<bool> = None;
        for (idx, raw) in content.lines().enumerate() {
            if let Some(title) = extract_js_test_title(raw.trim()) {
                let is_vitest = *uses_vitest.get_or_insert_with(|| {
                    ["vitest.config.ts", "vitest.config.js", "vitest.config.mts"]
                        .iter()
                        .any(|f| workspace.join(f).is_file())
                });
                let quoted_rel = sh_single_quote(&clean_rel);
                let quoted_title = sh_single_quote(&title);
                let command = if is_vitest {
                    format!("npx vitest run {quoted_rel} -t {quoted_title}")
                } else {
                    format!("npx jest {quoted_rel} -t {quoted_title}")
                };
                out.push(DetectedFileTest {
                    name: title,
                    line: idx + 1,
                    runner: if is_vitest { "vitest" } else { "jest" },
                    command,
                });
                if out.len() >= 60 {
                    break;
                }
            }
        }
    } else if lower.ends_with(".py") {
        for (idx, raw) in content.lines().enumerate() {
            let tr = raw.trim();
            if tr.starts_with("def test_") || tr.starts_with("async def test_") {
                if let Some(fn_name) = parse_ident_after(tr, "def ") {
                    let quoted_rel = sh_single_quote(&clean_rel);
                    out.push(DetectedFileTest {
                        command: format!("pytest {quoted_rel} -k {fn_name} -v"),
                        name: fn_name,
                        line: idx + 1,
                        runner: "pytest",
                    });
                    if out.len() >= 60 {
                        break;
                    }
                }
            }
        }
    } else if lower.ends_with("_test.go") {
        let pkg_dir = Path::new(&clean_rel)
            .parent()
            .and_then(|p| p.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(".");
        let pkg_arg = if pkg_dir == "." {
            ".".to_string()
        } else {
            format!("./{pkg_dir}")
        };
        for (idx, raw) in content.lines().enumerate() {
            let tr = raw.trim();
            if tr.starts_with("func Test") {
                if let Some(fn_name) = parse_ident_after(tr, "func ") {
                    let quoted_pkg = sh_single_quote(&pkg_arg);
                    let quoted_run = sh_single_quote(&format!("^{fn_name}$"));
                    out.push(DetectedFileTest {
                        command: format!("go test {quoted_pkg} -run {quoted_run} -v"),
                        name: fn_name,
                        line: idx + 1,
                        runner: "go",
                    });
                    if out.len() >= 60 {
                        break;
                    }
                }
            }
        }
    }

    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedFileRef {
    pub rel_path: String,
    pub line: usize,
    pub col: Option<usize>,
    pub label: String,
}

fn try_resolve_workspace_file_candidate(
    workspace: &Path,
    ws_prefix: &str,
    raw_path: &str,
) -> Option<String> {
    let trimmed = raw_path
        .trim()
        .trim_matches(['"', '\'', '(', ')', '[', ']', '<', '>', ',', ';'])
        .replace('\\', "/");
    if trimmed.is_empty() {
        return None;
    }
    let rel_candidate = if !ws_prefix.is_empty() && trimmed.starts_with(ws_prefix) {
        trimmed[ws_prefix.len()..]
            .trim_start_matches('/')
            .to_string()
    } else {
        trimmed.trim_start_matches("./").to_string()
    };
    if rel_candidate.is_empty() || rel_candidate.starts_with('/') || rel_candidate.starts_with('-')
    {
        return None;
    }
    let rel_path = Path::new(&rel_candidate);
    if rel_path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return None;
    }
    if workspace.join(rel_path).is_file() {
        Some(rel_candidate)
    } else {
        None
    }
}

fn resolve_cached_workspace_file<'a>(
    workspace: &Path,
    ws_prefix: &str,
    candidate: &'a str,
    cache: &mut std::collections::HashMap<&'a str, Option<String>>,
) -> Option<String> {
    if let Some(cached) = cache.get(candidate) {
        return cached.clone();
    }
    let resolved = try_resolve_workspace_file_candidate(workspace, ws_prefix, candidate);
    cache.insert(candidate, resolved.clone());
    resolved
}

pub fn extract_workspace_file_refs(
    workspace: &Path,
    text: &str,
    limit: usize,
) -> Vec<ExtractedFileRef> {
    let cap = limit.clamp(1, 32);
    let ws_prefix = workspace.to_string_lossy().replace('\\', "/");
    let mut refs = Vec::new();
    let mut seen = HashSet::new();
    let mut path_cache: std::collections::HashMap<&str, Option<String>> =
        std::collections::HashMap::new();

    for line in text.lines() {
        // Python traceback: File "path/to/file.py", line 42
        if let Some(fidx) = line.find("File \"") {
            let rest = &line[fidx + 6..];
            if let Some(qidx) = rest.find('"') {
                let py_path = &rest[..qidx];
                if let Some(lidx) = rest[qidx..].find("line ") {
                    let num_tail = &rest[qidx + lidx + 5..];
                    let num_end = num_tail
                        .bytes()
                        .position(|b| !b.is_ascii_digit())
                        .unwrap_or(num_tail.len());
                    if let Ok(ln) = num_tail[..num_end].parse::<usize>() {
                        if ln > 0 {
                            if let Some(rel) = resolve_cached_workspace_file(
                                workspace,
                                &ws_prefix,
                                py_path,
                                &mut path_cache,
                            ) {
                                if seen.insert((rel.clone(), ln)) {
                                    refs.push(ExtractedFileRef {
                                        label: format!("{rel}:{ln}"),
                                        rel_path: rel,
                                        line: ln,
                                        col: None,
                                    });
                                    if refs.len() >= cap {
                                        return refs;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Generic token path:line[:col]
        for raw_tok in line.split_whitespace() {
            let tok = raw_tok.trim_matches(['"', '\'', '(', ')', '[', ']', '<', '>', ',', ';']);
            if !tok.contains(':')
                || tok.starts_with("http://")
                || tok.starts_with("https://")
                || tok.starts_with("ws://")
                || tok.starts_with("wss://")
            {
                continue;
            }
            let mut parts = tok.rsplitn(3, ':');
            let Some(p0) = parts.next() else {
                continue;
            };
            if p0.is_empty() || !p0.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Some(p1) = parts.next() else {
                continue;
            };
            let (path_part, line_no, col_no) = if let Some(p2) = parts.next() {
                if !p1.is_empty() && p1.bytes().all(|b| b.is_ascii_digit()) {
                    (p2, p1.parse::<usize>().ok(), p0.parse::<usize>().ok())
                } else {
                    let path_end = tok.len().saturating_sub(p0.len() + 1);
                    (&tok[..path_end], p0.parse::<usize>().ok(), None)
                }
            } else {
                let path_end = tok.len().saturating_sub(p0.len() + 1);
                (&tok[..path_end], p0.parse::<usize>().ok(), None)
            };
            if path_part.is_empty() || path_part.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Some(ln) = line_no.filter(|&n| n > 0) else {
                continue;
            };
            if let Some(rel) =
                resolve_cached_workspace_file(workspace, &ws_prefix, path_part, &mut path_cache)
            {
                if seen.insert((rel.clone(), ln)) {
                    let label = match col_no {
                        Some(c) => format!("{rel}:{ln}:{c}"),
                        None => format!("{rel}:{ln}"),
                    };
                    refs.push(ExtractedFileRef {
                        rel_path: rel,
                        line: ln,
                        col: col_no,
                        label,
                    });
                    if refs.len() >= cap {
                        return refs;
                    }
                }
            }
        }
    }

    refs
}

// Wave 20 #5: Local LCS line diff (clipboard / two-file compare)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalDiffKind {
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalDiffLine {
    pub kind: LocalDiffKind,
    pub left_line: Option<usize>,
    pub right_line: Option<usize>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalDiffReport {
    pub left_label: String,
    pub right_label: String,
    pub added: usize,
    pub removed: usize,
    pub truncated: bool,
    pub lines: Vec<LocalDiffLine>,
}

pub fn compute_local_line_diff(
    left_label: &str,
    left_text: &str,
    right_label: &str,
    right_text: &str,
) -> LocalDiffReport {
    const MAX_DIFF_LINES: usize = 800;
    let mut left_all: Vec<&str> = left_text.lines().collect();
    let mut right_all: Vec<&str> = right_text.lines().collect();
    let truncated = left_all.len() > MAX_DIFF_LINES || right_all.len() > MAX_DIFF_LINES;
    if left_all.len() > MAX_DIFF_LINES {
        left_all.truncate(MAX_DIFF_LINES);
    }
    if right_all.len() > MAX_DIFF_LINES {
        right_all.truncate(MAX_DIFF_LINES);
    }

    let mut prefix = 0usize;
    while prefix < left_all.len()
        && prefix < right_all.len()
        && left_all[prefix] == right_all[prefix]
    {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix + prefix < left_all.len()
        && suffix + prefix < right_all.len()
        && left_all[left_all.len() - 1 - suffix] == right_all[right_all.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let left_mid = &left_all[prefix..left_all.len() - suffix];
    let right_mid = &right_all[prefix..right_all.len() - suffix];
    let n = left_mid.len();
    let m = right_mid.len();

    let mut lines = Vec::with_capacity(left_all.len().max(right_all.len()));
    for (idx, text) in left_all[..prefix].iter().enumerate() {
        lines.push(LocalDiffLine {
            kind: LocalDiffKind::Context,
            left_line: Some(idx + 1),
            right_line: Some(idx + 1),
            text: (*text).to_string(),
        });
    }

    let mut added = 0usize;
    let mut removed = 0usize;

    if n * m <= 400_000 {
        let cols = m + 1;
        let mut dp = vec![0u32; (n + 1) * cols];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i * cols + j] = if left_mid[i] == right_mid[j] {
                    dp[(i + 1) * cols + (j + 1)] + 1
                } else {
                    dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
                };
            }
        }
        let mut i = 0usize;
        let mut j = 0usize;
        while i < n && j < m {
            if left_mid[i] == right_mid[j] {
                lines.push(LocalDiffLine {
                    kind: LocalDiffKind::Context,
                    left_line: Some(prefix + i + 1),
                    right_line: Some(prefix + j + 1),
                    text: left_mid[i].to_string(),
                });
                i += 1;
                j += 1;
            } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
                lines.push(LocalDiffLine {
                    kind: LocalDiffKind::Removed,
                    left_line: Some(prefix + i + 1),
                    right_line: None,
                    text: left_mid[i].to_string(),
                });
                removed += 1;
                i += 1;
            } else {
                lines.push(LocalDiffLine {
                    kind: LocalDiffKind::Added,
                    left_line: None,
                    right_line: Some(prefix + j + 1),
                    text: right_mid[j].to_string(),
                });
                added += 1;
                j += 1;
            }
        }
        while i < n {
            lines.push(LocalDiffLine {
                kind: LocalDiffKind::Removed,
                left_line: Some(prefix + i + 1),
                right_line: None,
                text: left_mid[i].to_string(),
            });
            removed += 1;
            i += 1;
        }
        while j < m {
            lines.push(LocalDiffLine {
                kind: LocalDiffKind::Added,
                left_line: None,
                right_line: Some(prefix + j + 1),
                text: right_mid[j].to_string(),
            });
            added += 1;
            j += 1;
        }
    } else {
        for (i, text) in left_mid.iter().enumerate() {
            lines.push(LocalDiffLine {
                kind: LocalDiffKind::Removed,
                left_line: Some(prefix + i + 1),
                right_line: None,
                text: (*text).to_string(),
            });
            removed += 1;
        }
        for (j, text) in right_mid.iter().enumerate() {
            lines.push(LocalDiffLine {
                kind: LocalDiffKind::Added,
                left_line: None,
                right_line: Some(prefix + j + 1),
                text: (*text).to_string(),
            });
            added += 1;
        }
    }

    for k in 0..suffix {
        let l_idx = left_all.len() - suffix + k;
        let r_idx = right_all.len() - suffix + k;
        lines.push(LocalDiffLine {
            kind: LocalDiffKind::Context,
            left_line: Some(l_idx + 1),
            right_line: Some(r_idx + 1),
            text: left_all[l_idx].to_string(),
        });
    }

    LocalDiffReport {
        left_label: left_label.to_string(),
        right_label: right_label.to_string(),
        added,
        removed,
        truncated,
        lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_file_tests_single_quotes_js_titles_and_paths() {
        let dir = tempfile::tempdir().unwrap();
        let src = "it(\"works with $(touch /tmp/pwn) `id` and 'quote'\", () => {});\n";
        let detected = detect_file_tests(dir.path(), "src/app test.spec.ts", src);
        assert_eq!(detected.len(), 1);
        assert!(detected[0].command.contains(
            "'src/app test.spec.ts' -t 'works with $(touch /tmp/pwn) `id` and '\\''quote'\\'''"
        ));
        assert!(!detected[0].command.contains('"'));
    }
}
