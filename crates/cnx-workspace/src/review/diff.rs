use super::*;

pub const MAX_REVIEW_UNTRACKED_FILES: usize = 2_000;

/// Extracts changed symbol names and approximate hunk target line numbers from a unified diff.
pub fn extract_diff_symbols(diff: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in diff.lines() {
        if let Some(after_at) = line.strip_prefix("@@ ") {
            if let Some((_, rest)) = after_at.split_once(" @@") {
                let target_line = after_at
                    .split_whitespace()
                    .find(|tok| tok.starts_with('+'))
                    .and_then(|tok| tok.trim_start_matches('+').split(',').next())
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(1);
                let sym = rest.trim();
                if !sym.is_empty() && seen.insert(sym) {
                    out.push((sym.chars().take(60).collect(), target_line));
                }
            }
        }
    }
    out
}

/// Saves inline edits to a workspace-relative file safely (no path escape, no symlink traversal, no `.git` writes).
pub async fn save_review_file_content(
    workspace: &Path,
    rel_path: &str,
    content: &str,
) -> Result<()> {
    let target = crate::file_browser::resolve_safe_workspace_write_path(workspace, rel_path, true)?;
    tokio::fs::write(&target, content).await?;
    Ok(())
}

fn parse_diff_git_header_path(after: &str) -> String {
    let trimmed = after.trim();
    if let Some(idx) = trimmed.rfind(" \"b/") {
        return trimmed[idx + 4..].trim_end_matches('"').to_string();
    }
    if let Some(idx) = trimmed.rfind(" b/") {
        return trimmed[idx + 3..].to_string();
    }
    trimmed
        .split_whitespace()
        .last()
        .map(|p| p.trim_matches('"'))
        .map(|p| p.strip_prefix("b/").unwrap_or(p))
        .unwrap_or("unknown")
        .to_string()
}

/// Splits a multi-file unified PR diff into `(relative_path, per_file_diff)` segments.
pub fn parse_pr_diff_files(raw_diff: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut current_path: Option<String> = None;
    let mut current_buf = String::new();
    for line in raw_diff.lines() {
        if let Some(after) = line.strip_prefix("diff --git ") {
            if let Some(prev) = current_path.take() {
                out.push((prev, std::mem::take(&mut current_buf)));
            }
            current_path = Some(parse_diff_git_header_path(after));
        } else if let Some(after_plus) = line.strip_prefix("+++ ") {
            let clean = after_plus.trim().trim_matches('"');
            if let Some(rel) = clean.strip_prefix("b/") {
                if !rel.is_empty() {
                    current_path = Some(rel.to_string());
                }
            }
        }
        current_buf.push_str(line);
        current_buf.push('\n');
    }
    if let Some(prev) = current_path {
        out.push((prev, current_buf));
    }
    out
}

pub async fn branch_diff_base(workspace: &Path) -> Option<String> {
    let (branches, active) = branch_state(workspace).await;
    // Prefer remote tracking default branch (`origin/<default>`) so linked worktrees compare
    // against the remote branch even when a stale local branch shares the same name (Codex 26.1201).
    if let Ok(sym) = git(
        workspace,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
    .await
    {
        let remote_head = String::from_utf8_lossy(&sym).trim().to_string();
        if let Some(short) = remote_head.strip_prefix("origin/") {
            if short != active && !short.is_empty() {
                return Some(remote_head);
            }
        }
    }
    for candidate in ["main", "master"] {
        if candidate == active {
            continue;
        }
        let remote_ref = format!("refs/remotes/origin/{candidate}");
        if git(
            workspace,
            &["rev-parse", "--verify", "--quiet", &remote_ref],
        )
        .await
        .is_ok()
        {
            return Some(format!("origin/{candidate}"));
        }
        if branches.iter().any(|b| b == candidate) {
            return Some(candidate.to_string());
        }
    }
    None
}

pub async fn snapshot(
    workspace: &Path,
    mode: ReviewMode,
    selected: Option<String>,
) -> Result<ReviewSnapshot> {
    snapshot_with_base(workspace, mode, selected, None).await
}

pub async fn snapshot_with_base(
    workspace: &Path,
    mode: ReviewMode,
    selected: Option<String>,
    custom_base_ref: Option<&str>,
) -> Result<ReviewSnapshot> {
    snapshot_with_options(workspace, mode, selected, custom_base_ref, false).await
}

pub async fn snapshot_with_options(
    workspace: &Path,
    mode: ReviewMode,
    selected: Option<String>,
    custom_base_ref: Option<&str>,
    ignore_whitespace: bool,
) -> Result<ReviewSnapshot> {
    snapshot_with_options_and_context(
        workspace,
        mode,
        selected,
        custom_base_ref,
        ignore_whitespace,
        3,
    )
    .await
}

pub async fn snapshot_with_options_and_context(
    workspace: &Path,
    mode: ReviewMode,
    selected: Option<String>,
    custom_base_ref: Option<&str>,
    ignore_whitespace: bool,
    context_lines: usize,
) -> Result<ReviewSnapshot> {
    super::ensure_git_worktree(workspace).await?;
    let branch_base = if mode == ReviewMode::Branch {
        if let Some(custom) = custom_base_ref.map(str::trim).filter(|s| !s.is_empty()) {
            Some(custom.to_string())
        } else {
            branch_diff_base(workspace).await
        }
    } else {
        None
    };
    let branch_range = branch_base.as_deref().map(|b| format!("{b}..HEAD"));
    let files: Vec<String> = if mode == ReviewMode::LastTurn {
        let tracked = git(
            workspace,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--name-only",
                "-z",
                "HEAD",
            ],
        )
        .await
        .unwrap_or_default();
        let untracked = git(
            workspace,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )
        .await
        .unwrap_or_default();
        let mut merged = Vec::new();
        for (s_idx, src) in [&tracked, &untracked].iter().enumerate() {
            let cap = if s_idx == 1 {
                MAX_REVIEW_UNTRACKED_FILES
            } else {
                usize::MAX
            };
            for raw in src
                .split(|byte| *byte == 0)
                .filter(|n| !n.is_empty())
                .take(cap)
            {
                let p = String::from_utf8_lossy(raw).into_owned();
                if !merged.contains(&p) {
                    merged.push(p);
                }
            }
        }
        merged
    } else {
        let args: Vec<&str> = match mode {
            ReviewMode::Unstaged | ReviewMode::LastTurn => vec![
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--name-only",
                "-z",
            ],
            ReviewMode::Staged => vec![
                "diff",
                "--cached",
                "--no-ext-diff",
                "--no-textconv",
                "--name-only",
                "-z",
            ],
            ReviewMode::Untracked => vec!["ls-files", "--others", "--exclude-standard", "-z"],
            ReviewMode::Branch => {
                if let Some(ref range) = branch_range {
                    vec![
                        "diff",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--name-only",
                        "-z",
                        range.as_str(),
                    ]
                } else {
                    vec![
                        "diff",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--name-only",
                        "-z",
                        "HEAD~1..HEAD",
                    ]
                }
            }
        };
        let bytes = match git(workspace, &args).await {
            Ok(b) => b,
            Err(_) if mode == ReviewMode::Branch => Vec::new(),
            Err(e) => return Err(e),
        };
        let cap = if mode == ReviewMode::Untracked {
            MAX_REVIEW_UNTRACKED_FILES
        } else {
            usize::MAX
        };
        bytes
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
            .take(cap)
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect()
    };
    let selected = match selected {
        Some(path) if files.contains(&path) => Some(path),
        Some(_) => None,
        None => files.first().cloned(),
    };
    let diff = if let Some(path) = &selected {
        if mode == ReviewMode::Untracked {
            let full = workspace.join(path);
            match untracked_preview(workspace, &full).await {
                Ok(text) => text,
                Err(error) => format!("Preview unavailable: {error}"),
            }
        } else {
            let u_flag = format!("-U{}", context_lines.clamp(1, 50));
            let mut args = vec![
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                u_flag.as_str(),
            ];
            if ignore_whitespace {
                args.push("-w");
            }
            if mode == ReviewMode::Staged {
                args.push("--cached");
            } else if mode == ReviewMode::LastTurn {
                args.push("HEAD");
            } else if mode == ReviewMode::Branch {
                args.push(branch_range.as_deref().unwrap_or("HEAD~1..HEAD"));
            }
            args.extend(["--", path]);
            let output = git_output(workspace, &args, PREVIEW_LIMIT + 1).await?;
            if output.contains_nul {
                BINARY_PREVIEW.into()
            } else if output.bytes.is_empty() && mode == ReviewMode::LastTurn {
                let full = workspace.join(path);
                untracked_preview(workspace, &full)
                    .await
                    .unwrap_or_default()
            } else {
                preview(output.bytes)
            }
        }
    } else {
        String::new()
    };
    let conflicts = list_conflicted_files(workspace).await;
    let mut conflict_hunks = std::collections::HashMap::with_capacity(conflicts.len());
    for cpath in &conflicts {
        let full_path = workspace.join(cpath);
        if let Ok(meta) = tokio::fs::metadata(&full_path).await {
            if meta.len() <= 512 * 1024 {
                if let Ok(raw) = tokio::fs::read_to_string(&full_path).await {
                    conflict_hunks.insert(cpath.clone(), parse_conflict_hunks(&raw));
                }
            }
        }
    }
    let (total_additions, total_deletions) = compute_diff_line_totals(
        workspace,
        mode,
        branch_range.as_deref(),
        ignore_whitespace,
        &files,
    )
    .await;
    Ok(ReviewSnapshot {
        files,
        conflicts,
        conflict_hunks,
        selected,
        diff,
        total_additions,
        total_deletions,
    })
}
pub fn count_diff_search_matches(diff: &str, query: &str) -> usize {
    let q = query.trim();
    if q.is_empty() {
        return 0;
    }
    diff.lines()
        .filter(|line| cnx_protocol::util::contains_ignore_case(line, q))
        .count()
}

async fn untracked_preview(workspace: &Path, full: &Path) -> Result<String> {
    let canonical = tokio::fs::canonicalize(full)
        .await
        .context("file cannot be read")?;
    let root = tokio::fs::canonicalize(workspace)
        .await
        .context("workspace cannot be read")?;
    if !canonical.starts_with(root) {
        bail!("file resolves outside this workspace");
    }
    let metadata = tokio::fs::metadata(&canonical)
        .await
        .context("file metadata unavailable")?;
    if !metadata.is_file() || metadata.len() > PREVIEW_LIMIT as u64 {
        bail!("not a regular file or larger than 1 MiB");
    }
    let file = tokio::fs::File::open(canonical)
        .await
        .context("file cannot be read")?;
    read_file_preview(file).await
}

pub(super) async fn read_file_preview(file: tokio::fs::File) -> Result<String> {
    let mut bytes = Vec::new();
    file.take(PREVIEW_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .context("file cannot be read")?;
    Ok(preview(bytes))
}

fn parse_hunk_start(range: &str) -> Option<usize> {
    let trimmed = range.trim().trim_start_matches(['-', '+']);
    let start_str = trimmed.split(',').next()?;
    start_str.parse::<usize>().ok()
}

pub fn parse_unified_diff(raw: &str) -> Vec<DiffHunk> {
    let mut hunks = Vec::new();
    let mut current: Option<DiffHunk> = None;
    let mut old_line = 0usize;
    let mut new_line = 0usize;

    for line in raw.lines() {
        if line.starts_with("@@") {
            if let Some(prev) = current.take() {
                hunks.push(prev);
            }
            let after_at = line.trim_start_matches("@@").trim();
            let mut parts = after_at.split_whitespace();
            if let (Some(old_part), Some(new_part)) = (parts.next(), parts.next()) {
                old_line = parse_hunk_start(old_part).unwrap_or(1);
                new_line = parse_hunk_start(new_part).unwrap_or(1);
            } else {
                old_line = 1;
                new_line = 1;
            }
            current = Some(DiffHunk {
                header: line.to_string(),
                lines: Vec::new(),
            });
            continue;
        }

        let Some(active) = current.as_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix('+') {
            active.lines.push(DiffLine {
                kind: DiffLineKind::Added,
                old_line: None,
                new_line: Some(new_line),
                text: rest.to_string(),
                no_newline_after: false,
            });
            new_line += 1;
        } else if let Some(rest) = line.strip_prefix('-') {
            active.lines.push(DiffLine {
                kind: DiffLineKind::Removed,
                old_line: Some(old_line),
                new_line: None,
                text: rest.to_string(),
                no_newline_after: false,
            });
            old_line += 1;
        } else if let Some(rest) = line.strip_prefix(' ') {
            active.lines.push(DiffLine {
                kind: DiffLineKind::Context,
                old_line: Some(old_line),
                new_line: Some(new_line),
                text: rest.to_string(),
                no_newline_after: false,
            });
            old_line += 1;
            new_line += 1;
        } else if line.starts_with("\\ No newline") {
            if let Some(last) = active.lines.last_mut() {
                last.no_newline_after = true;
            }
        }
    }
    if let Some(last) = current {
        hunks.push(last);
    }
    hunks
}

pub fn build_hunk_patch(file_path: &str, hunk: &DiffHunk) -> String {
    let clean = file_path.trim_start_matches("./");
    let mut patch = format!(
        "diff --git a/{clean} b/{clean}\n--- a/{clean}\n+++ b/{clean}\n{}\n",
        hunk.header
    );
    for line in &hunk.lines {
        let prefix = match line.kind {
            DiffLineKind::Context => ' ',
            DiffLineKind::Added => '+',
            DiffLineKind::Removed => '-',
        };
        patch.push(prefix);
        patch.push_str(&line.text);
        patch.push('\n');
        if line.no_newline_after {
            patch.push_str("\\ No newline at end of file\n");
        }
    }
    patch
}

/// Builds an exact unified patch applying or reverting only `selected_line_indices` inside `hunk`.
pub fn build_line_patch(
    file_path: &str,
    hunk: &DiffHunk,
    selected_line_indices: &[usize],
    reverse: bool,
) -> Option<String> {
    let selected: std::collections::HashSet<usize> =
        selected_line_indices.iter().copied().collect();
    if selected.is_empty() {
        return None;
    }
    let clean = file_path.trim_start_matches("./");
    let after_at = hunk.header.trim_start_matches("@@").trim();
    let mut parts = after_at.split_whitespace();
    let old_start = parts.next().and_then(parse_hunk_start).unwrap_or(1);
    let new_start = parts.next().and_then(parse_hunk_start).unwrap_or(1);

    let mut body_lines = Vec::new();
    let mut old_count = 0usize;
    let mut new_count = 0usize;
    let mut has_change = false;

    for (idx, line) in hunk.lines.iter().enumerate() {
        let is_selected = selected.contains(&idx);
        match line.kind {
            DiffLineKind::Context => {
                old_count += 1;
                new_count += 1;
                body_lines.push(format!(" {}", line.text));
            }
            DiffLineKind::Added => {
                if !reverse {
                    if is_selected {
                        new_count += 1;
                        has_change = true;
                        body_lines.push(format!("+{}", line.text));
                    }
                } else {
                    old_count += 1;
                    if is_selected {
                        has_change = true;
                        body_lines.push(format!("-{}", line.text));
                    } else {
                        new_count += 1;
                        body_lines.push(format!(" {}", line.text));
                    }
                }
            }
            DiffLineKind::Removed => {
                if !reverse {
                    old_count += 1;
                    if is_selected {
                        has_change = true;
                        body_lines.push(format!("-{}", line.text));
                    } else {
                        new_count += 1;
                        body_lines.push(format!(" {}", line.text));
                    }
                } else if is_selected {
                    new_count += 1;
                    has_change = true;
                    body_lines.push(format!("+{}", line.text));
                }
            }
        }
    }

    if !has_change {
        return None;
    }
    Some(format!(
        "diff --git a/{clean} b/{clean}\n--- a/{clean}\n+++ b/{clean}\n@@ -{old_start},{old_count} +{new_start},{new_count} @@\n{}\n",
        body_lines.join("\n")
    ))
}

pub fn build_split_rows(hunk: &DiffHunk) -> Vec<SplitDiffRow> {
    let mut rows = Vec::new();
    let mut idx = 0usize;
    let lines = &hunk.lines;
    while idx < lines.len() {
        match lines[idx].kind {
            DiffLineKind::Context => {
                rows.push(SplitDiffRow {
                    left: Some(lines[idx].clone()),
                    right: Some(lines[idx].clone()),
                });
                idx += 1;
            }
            DiffLineKind::Removed => {
                let mut removed = Vec::new();
                while idx < lines.len() && lines[idx].kind == DiffLineKind::Removed {
                    removed.push(lines[idx].clone());
                    idx += 1;
                }
                let mut added = Vec::new();
                while idx < lines.len() && lines[idx].kind == DiffLineKind::Added {
                    added.push(lines[idx].clone());
                    idx += 1;
                }
                let pair_len = removed.len().max(added.len());
                for p in 0..pair_len {
                    rows.push(SplitDiffRow {
                        left: removed.get(p).cloned(),
                        right: added.get(p).cloned(),
                    });
                }
            }
            DiffLineKind::Added => {
                rows.push(SplitDiffRow {
                    left: None,
                    right: Some(lines[idx].clone()),
                });
                idx += 1;
            }
        }
    }
    rows
}

pub async fn apply_hunk_patch(
    workspace: &Path,
    patch: &str,
    cached: bool,
    reverse: bool,
) -> Result<()> {
    let mut args = vec!["apply", "--whitespace=nowarn"];
    if cached {
        args.push("--cached");
    }
    if reverse {
        args.push("-R");
    }
    args.push("-");

    let mut cmd = Command::new("git");
    cnx_protocol::process::hide_tokio_console_window(&mut cmd);
    cmd.args(&args)
        .current_dir(workspace)
        .env("GIT_OPTIONAL_LOCKS", "0");
    let (status, _, stderr) = run_command_bounded(
        &mut cmd,
        Some(patch.as_bytes()),
        git_timeout(),
        64 * 1024,
        GIT_STDERR_LIMIT,
        "Git apply timed out",
    )
    .await
    .map_err(map_git_launch_error)?;
    if !status.success() {
        let err = String::from_utf8_lossy(&stderr.bytes).trim().to_string();
        bail!("git apply failed: {err}");
    }
    Ok(())
}

pub async fn export_workspace_patch(
    workspace: &Path,
    mode: ReviewMode,
    custom_base_ref: Option<&str>,
) -> Result<String> {
    let range;
    let args: Vec<&str> = match mode {
        ReviewMode::Staged => vec!["diff", "--cached", "--no-color", "--no-ext-diff"],
        ReviewMode::Branch => {
            let base =
                if let Some(custom) = custom_base_ref.map(str::trim).filter(|s| !s.is_empty()) {
                    anyhow::ensure!(is_safe_git_ref(custom), "Invalid base git ref");
                    Some(custom.to_string())
                } else {
                    branch_diff_base(workspace).await
                };
            range = base
                .map(|b| format!("{b}..HEAD"))
                .unwrap_or_else(|| "HEAD~1..HEAD".to_string());
            vec!["diff", "--no-color", "--no-ext-diff", range.as_str()]
        }
        _ => vec!["diff", "--no-color", "--no-ext-diff"],
    };
    let bytes = git(workspace, &args).await?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

pub async fn apply_raw_patch(workspace: &Path, patch_text: &str) -> Result<String> {
    if patch_text.trim().is_empty() {
        bail!("Patch content is empty");
    }
    apply_hunk_patch(workspace, patch_text, false, false).await?;
    Ok("Patch applied to working tree".to_string())
}

pub async fn export_unified_patch(
    workspace: &Path,
    staged_only: bool,
    dest: &Path,
) -> Result<usize> {
    let args: &[&str] = if staged_only {
        &["diff", "--cached"]
    } else {
        &["diff", "HEAD"]
    };
    let out = match git(workspace, args).await {
        Ok(bytes) if !bytes.is_empty() => bytes,
        _ => git(workspace, &["diff"]).await?,
    };
    if out.is_empty() {
        bail!("No local diff changes to export");
    }
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(dest, &out)
        .await
        .with_context(|| format!("Failed to write patch file {}", dest.display()))?;
    Ok(out.len())
}

pub async fn check_and_apply_patch(
    workspace: &Path,
    patch_path: &Path,
    check_only: bool,
) -> Result<String> {
    anyhow::ensure!(
        patch_path.is_file(),
        "Patch file not found: {}",
        patch_path.display()
    );
    let path_str = patch_path.to_string_lossy().into_owned();
    let check_out = git(workspace, &["apply", "--check", "--stat", "--", &path_str]).await?;
    let stat = String::from_utf8_lossy(&check_out).trim().to_string();
    if check_only {
        return Ok(if stat.is_empty() {
            format!(
                "Patch {} passed git apply --check cleanly.",
                patch_path.display()
            )
        } else {
            format!("Patch check OK:\n{stat}")
        });
    }
    git(workspace, &["apply", "--", &path_str]).await?;
    Ok(if stat.is_empty() {
        format!("Applied patch {}", patch_path.display())
    } else {
        format!("Applied patch:\n{stat}")
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffWordSpan {
    pub text: String,
    pub changed: bool,
}

fn tokenize_diff_words(line: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start = None;
    let mut is_word_token = false;
    for (idx, ch) in line.char_indices() {
        let w = ch.is_alphanumeric() || ch == '_';
        match start {
            None => {
                start = Some(idx);
                is_word_token = w;
            }
            Some(s) if w != is_word_token || (!w && !ch.is_whitespace()) => {
                tokens.push(&line[s..idx]);
                start = Some(idx);
                is_word_token = w;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        tokens.push(&line[s..]);
    }
    tokens
}

fn word_diff_middle_range(
    base: &str,
    tokens: &[&str],
    prefix: usize,
    suffix: usize,
) -> Option<std::ops::Range<usize>> {
    let mid_end = tokens.len().saturating_sub(suffix);
    if prefix >= mid_end {
        return None;
    }
    let base_ptr = base.as_ptr() as usize;
    let start = tokens[prefix].as_ptr() as usize - base_ptr;
    let last = tokens[mid_end - 1];
    let end = (last.as_ptr() as usize - base_ptr) + last.len();
    (end > start).then_some(start..end)
}

/// Computes zero-allocation changed byte ranges between an old and new line pair.
pub fn compute_word_diff_ranges(
    old_line: &str,
    new_line: &str,
) -> (
    Option<std::ops::Range<usize>>,
    Option<std::ops::Range<usize>>,
) {
    let a = tokenize_diff_words(old_line);
    let b = tokenize_diff_words(new_line);
    let mut prefix = 0usize;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix + prefix < a.len()
        && suffix + prefix < b.len()
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    (
        word_diff_middle_range(old_line, &a, prefix, suffix),
        word_diff_middle_range(new_line, &b, prefix, suffix),
    )
}

fn spans_from_range(
    line: &str,
    changed_range: Option<std::ops::Range<usize>>,
) -> Vec<DiffWordSpan> {
    let Some(range) = changed_range else {
        return if line.is_empty() {
            Vec::new()
        } else {
            vec![DiffWordSpan {
                text: line.to_string(),
                changed: false,
            }]
        };
    };
    let mut out = Vec::with_capacity(3);
    if range.start > 0 {
        out.push(DiffWordSpan {
            text: line[..range.start].to_string(),
            changed: false,
        });
    }
    if range.end > range.start {
        out.push(DiffWordSpan {
            text: line[range.start..range.end].to_string(),
            changed: true,
        });
    }
    if range.end < line.len() {
        out.push(DiffWordSpan {
            text: line[range.end..].to_string(),
            changed: false,
        });
    }
    out
}

/// Computes word-level inline diff spans between an old and new line pair.
pub fn compute_word_diff_pair(
    old_line: &str,
    new_line: &str,
) -> (Vec<DiffWordSpan>, Vec<DiffWordSpan>) {
    let (old_range, new_range) = compute_word_diff_ranges(old_line, new_line);
    (
        spans_from_range(old_line, old_range),
        spans_from_range(new_line, new_range),
    )
}

pub fn is_previewable_image_path(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

pub async fn load_git_head_image_bytes(workspace: &Path, rel_path: &str) -> Option<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
    let spec = format!("HEAD:{rel_path}");
    let mut git_cmd = tokio::process::Command::new("git");
    cnx_protocol::process::hide_std_console_window(git_cmd.as_std_mut());
    let mut child = git_cmd
        .args(["show", &spec])
        .current_dir(workspace)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let fut = async move {
        let mut out = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let n = stdout.read(&mut chunk).await.ok()?;
            if n == 0 {
                break;
            }
            if out.len().saturating_add(n) > MAX_IMAGE_BYTES {
                return None;
            }
            out.extend_from_slice(&chunk[..n]);
        }
        let status = child.wait().await.ok()?;
        if !status.success() || out.is_empty() {
            return None;
        }
        Some(out)
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), fut)
        .await
        .ok()
        .flatten()
}

pub const PREVIEW_IMAGE_MAX_BYTES: u64 = 20 * 1024 * 1024;

async fn read_bounded_preview_image(target: &Path) -> Option<Vec<u8>> {
    let meta = tokio::fs::metadata(target).await.ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > PREVIEW_IMAGE_MAX_BYTES {
        return None;
    }
    tokio::fs::read(target).await.ok()
}

pub async fn load_working_image_bytes(workspace: &Path, rel_path: &str) -> Option<Vec<u8>> {
    let root = tokio::fs::canonicalize(workspace).await.ok()?;
    let target = tokio::fs::canonicalize(root.join(rel_path)).await.ok()?;
    if !target.starts_with(&root) {
        return None;
    }
    read_bounded_preview_image(&target).await
}

/// Dedicated temp subdirectory used for composer/screenshot image preview files.
pub const IMAGE_PREVIEW_TEMP_SUBDIR: &str = "cnx-image-previews";

/// Loads image bytes for the preview pane from paths that are not relative to the repository
/// working tree: composer attachments, pasted images and window captures are written to temp
/// files before preview. Workspace-relative paths keep the strict workspace confinement; an
/// absolute path is only accepted when it resolves inside the dedicated `cnx-image-previews`
/// subdirectory of the system temp directory.
pub async fn load_preview_image_bytes(workspace: &Path, rel_path: &str) -> Option<Vec<u8>> {
    let path = Path::new(rel_path);
    if !path.is_absolute() {
        return load_working_image_bytes(workspace, rel_path).await;
    }
    let preview_root =
        tokio::fs::canonicalize(std::env::temp_dir().join(IMAGE_PREVIEW_TEMP_SUBDIR))
            .await
            .ok()?;
    let target = tokio::fs::canonicalize(path).await.ok()?;
    if !target.starts_with(&preview_root) {
        return None;
    }
    read_bounded_preview_image(&target).await
}

pub fn parse_git_numstat_totals(raw: &str) -> (usize, usize) {
    let mut added = 0usize;
    let mut deleted = 0usize;
    for line in raw.lines() {
        let mut parts = line.split('\t');
        let (Some(a), Some(d)) = (parts.next(), parts.next()) else {
            continue;
        };
        if let (Ok(an), Ok(dn)) = (a.trim().parse::<usize>(), d.trim().parse::<usize>()) {
            added = added.saturating_add(an);
            deleted = deleted.saturating_add(dn);
        }
    }
    (added, deleted)
}

pub fn count_unified_diff_lines(diff: &str) -> (usize, usize) {
    let mut added = 0usize;
    let mut deleted = 0usize;
    for line in diff.lines() {
        if line.starts_with('+') && !line.starts_with("+++ ") && line != "+++" {
            added = added.saturating_add(1);
        } else if line.starts_with('-') && !line.starts_with("--- ") && line != "---" {
            deleted = deleted.saturating_add(1);
        }
    }
    (added, deleted)
}

async fn compute_diff_line_totals(
    workspace: &Path,
    mode: ReviewMode,
    branch_range: Option<&str>,
    ignore_whitespace: bool,
    files: &[String],
) -> (usize, usize) {
    if files.is_empty() {
        return (0, 0);
    }
    if mode == ReviewMode::Untracked {
        let mut added = 0usize;
        for rel in files.iter().take(24) {
            let full = workspace.join(rel);
            if let Ok(meta) = tokio::fs::metadata(&full).await {
                if meta.is_file() && meta.len() <= 256 * 1024 {
                    if let Ok(bytes) = tokio::fs::read(&full).await {
                        if !bytes.contains(&0) {
                            added = added
                                .saturating_add(String::from_utf8_lossy(&bytes).lines().count());
                        }
                    }
                }
            }
        }
        return (added, 0);
    }
    let mut args = vec!["diff", "--no-ext-diff", "--no-textconv", "--numstat"];
    if ignore_whitespace {
        args.push("-w");
    }
    if mode == ReviewMode::Staged {
        args.push("--cached");
    } else if mode == ReviewMode::LastTurn {
        args.push("HEAD");
    } else if mode == ReviewMode::Branch {
        args.push(branch_range.unwrap_or("HEAD~1..HEAD"));
    }
    let file_refs: Vec<&str> = if mode == ReviewMode::LastTurn && files.len() <= 64 {
        files.iter().map(String::as_str).collect()
    } else {
        Vec::new()
    };
    if !file_refs.is_empty() {
        args.push("--");
        args.extend(file_refs.iter().copied());
    }
    let (mut add_n, del_n) = match git(workspace, &args).await {
        Ok(bytes) => parse_git_numstat_totals(&String::from_utf8_lossy(&bytes)),
        Err(_) => (0, 0),
    };
    if mode == ReviewMode::LastTurn {
        for rel in files.iter().take(24) {
            if git(workspace, &["ls-files", "--error-unmatch", "--", rel])
                .await
                .is_err()
            {
                let full = workspace.join(rel);
                if let Ok(meta) = tokio::fs::metadata(&full).await {
                    if meta.is_file() && meta.len() <= 256 * 1024 {
                        if let Ok(bytes) = tokio::fs::read(&full).await {
                            if !bytes.contains(&0) {
                                add_n = add_n.saturating_add(
                                    String::from_utf8_lossy(&bytes).lines().count(),
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    (add_n, del_n)
}

/// Identifies test files for official Codex Desktop's "Collapse test files by default" diff option.
pub fn is_test_file_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    let lower = normalized.to_ascii_lowercase();
    if lower.starts_with("tests/")
        || lower.starts_with("test/")
        || lower.starts_with("__tests__/")
        || lower.contains("/tests/")
        || lower.contains("/test/")
        || lower.contains("/__tests__/")
    {
        return true;
    }
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    file_name == "tests.rs"
        || file_name == "test.rs"
        || file_name == "conftest.py"
        || file_name.starts_with("test_")
        || file_name.ends_with("_test.rs")
        || file_name.ends_with("_tests.rs")
        || file_name.ends_with("_test.go")
        || file_name.ends_with("_test.py")
        || file_name.ends_with("test.java")
        || file_name.ends_with("tests.java")
        || file_name.ends_with("test.kt")
        || file_name.contains(".test.")
        || file_name.contains(".spec.")
}

/// Discards a single staged hunk from both the Git index (`--cached`) and the working tree.
pub async fn discard_staged_hunk(workspace: &Path, patch: &str) -> Result<()> {
    apply_hunk_patch(workspace, patch, false, true).await?;
    apply_hunk_patch(workspace, patch, true, true).await?;
    Ok(())
}

#[cfg(test)]
mod preview_image_tests {
    use super::{load_preview_image_bytes, load_working_image_bytes, IMAGE_PREVIEW_TEMP_SUBDIR};
    use std::path::Path;

    #[tokio::test]
    async fn preview_image_bytes_accepts_temp_attachments_and_rejects_other_absolute_paths() {
        let workspace = tempfile::tempdir().unwrap();
        let preview_dir = std::env::temp_dir().join(IMAGE_PREVIEW_TEMP_SUBDIR);
        tokio::fs::create_dir_all(&preview_dir).await.unwrap();
        let name = format!("cnx-preview-test-{}.png", std::process::id());
        let temp_file = preview_dir.join(&name);
        tokio::fs::write(&temp_file, b"png-bytes").await.unwrap();

        // Absolute temp attachments inside cnx-image-previews load.
        let loaded = load_preview_image_bytes(workspace.path(), &temp_file.to_string_lossy())
            .await
            .expect("temp attachment preview should load");
        assert_eq!(loaded, b"png-bytes");

        // High-DPI screenshots above 4 MiB (up to 20 MiB attachment budget) also load.
        let large_payload = vec![0x89u8; 5 * 1024 * 1024];
        tokio::fs::write(&temp_file, &large_payload).await.unwrap();
        let loaded_large = load_preview_image_bytes(workspace.path(), &temp_file.to_string_lossy())
            .await
            .expect("5 MiB temp attachment preview should load");
        assert_eq!(loaded_large.len(), large_payload.len());

        // Unrelated files directly inside system temp dir are rejected.
        let loose_temp = std::env::temp_dir().join(format!("cnx-loose-{}.png", std::process::id()));
        tokio::fs::write(&loose_temp, b"png-bytes").await.unwrap();
        assert!(
            load_preview_image_bytes(workspace.path(), &loose_temp.to_string_lossy())
                .await
                .is_none()
        );
        let _ = tokio::fs::remove_file(&loose_temp).await;

        // Workspace-relative paths keep the sandbox confinement.
        let outside =
            load_working_image_bytes(workspace.path(), &temp_file.to_string_lossy()).await;
        assert!(outside.is_none());
        assert!(
            load_preview_image_bytes(workspace.path(), "../../etc/passwd")
                .await
                .is_none()
        );

        // Absolute paths outside the temp directory are still refused.
        let outside_path = Path::new("/etc/hosts");
        assert!(
            load_preview_image_bytes(workspace.path(), &outside_path.to_string_lossy())
                .await
                .is_none()
        );
        let _ = tokio::fs::remove_file(&temp_file).await;
    }
}

#[cfg(test)]
mod diff_stats_tests {
    use super::{count_unified_diff_lines, is_test_file_path, parse_git_numstat_totals};

    #[test]
    fn parses_git_numstat_and_ignores_binary_entries() {
        let raw = "12\t4\tsrc/main.rs\n-\t-\tassets/logo.png\n8\t1\tcrates/app/lib.rs\n";
        assert_eq!(parse_git_numstat_totals(raw), (20, 5));
    }

    #[test]
    fn counts_unified_diff_additions_and_deletions_without_headers() {
        let diff = "--- a/foo.rs\n+++ b/foo.rs\n@@ -1,2 +1,3 @@\n-old\n+new1\n+new2\n unchanged\n";
        assert_eq!(count_unified_diff_lines(diff), (2, 1));
    }

    #[test]
    fn classifies_common_test_file_conventions_accurately() {
        assert!(is_test_file_path(
            "crates/cnx-protocol/tests/architecture_guardrails.rs"
        ));
        assert!(is_test_file_path("src/components/Button.test.tsx"));
        assert!(is_test_file_path("src/auth.spec.ts"));
        assert!(is_test_file_path("pkg/server/handler_test.go"));
        assert!(is_test_file_path("tests/e2e.py"));
        assert!(!is_test_file_path(
            "crates/cnx-desktop/src/panels/review_view.rs"
        ));
        assert!(!is_test_file_path("src/contest/latest.rs"));
    }
}
