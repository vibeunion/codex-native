use anyhow::{bail, Context, Result};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
};

const PREVIEW_LIMIT: usize = 1_048_576;
const GIT_LIST_LIMIT: usize = 16 * PREVIEW_LIMIT;
const GIT_STDERR_LIMIT: usize = 64 * 1024;
const BINARY_PREVIEW: &str = "Binary file; text preview unavailable.";

#[cfg(test)]
fn git_timeout() -> Duration {
    // The unit-test harness runs hundreds of tests concurrently, so process
    // startup can be delayed by the harness without reflecting app behavior.
    Duration::from_secs(60)
}

#[cfg(not(test))]
fn git_timeout() -> Duration {
    Duration::from_secs(15)
}

struct CapturedOutput {
    bytes: Vec<u8>,
    truncated: bool,
    contains_nul: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ReviewMode {
    #[default]
    Unstaged,
    Staged,
    Untracked,
    Branch,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DiffViewLayout {
    #[default]
    Unified,
    Split,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitDiffRow {
    pub left: Option<DiffLine>,
    pub right: Option<DiffLine>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrStatusSummary {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: String,
    pub checks_passed: usize,
    pub checks_failed: usize,
    pub checks_pending: usize,
    pub review_comments: Vec<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewComment {
    pub id: String,
    pub file_path: String,
    pub line_number: usize,
    pub line_content: String,
    pub body: String,
}

#[derive(Default)]
pub struct ReviewState {
    pub mode: ReviewMode,
    pub layout: DiffViewLayout,
    pub files: Vec<String>,
    pub conflicts: Vec<String>,
    pub conflict_hunks: std::collections::HashMap<String, Vec<ConflictHunk>>,
    pub stashes: Vec<GitStashEntry>,
    pub recent_commits: Vec<GitCommitEntry>,
    pub selected: Option<String>,
    pub diff: String,
    pub diff_version: u64,
    pub loading: bool,
    pub error: Option<String>,
    pub generation: u64,
    pub comments: Vec<ReviewComment>,
    pub branches: Vec<String>,
    pub active_branch: String,
    pub pr_status: Option<PrStatusSummary>,
    pub ignore_whitespace: bool,
    pub viewed_files: std::collections::HashSet<String>,
    pub active_hunk_index: usize,
}

impl ReviewState {
    pub fn set_diff(&mut self, diff: String) {
        self.diff = diff;
        self.diff_version = self.diff_version.wrapping_add(1);
    }

    pub fn clear_diff(&mut self) {
        self.diff.clear();
        self.diff_version = self.diff_version.wrapping_add(1);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitStashEntry {
    pub reference: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitCommitEntry {
    pub hash: String,
    pub short_hash: String,
    pub subject: String,
    pub author: String,
    pub date: String,
}
pub struct ReviewSnapshot {
    pub files: Vec<String>,
    pub conflicts: Vec<String>,
    pub conflict_hunks: std::collections::HashMap<String, Vec<ConflictHunk>>,
    pub selected: Option<String>,
    pub diff: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictResolutionChoice {
    Ours,
    Theirs,
    Both,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictHunk {
    pub ours: String,
    pub theirs: String,
}

pub fn parse_conflict_hunks(content: &str) -> Vec<ConflictHunk> {
    let mut hunks = Vec::new();
    let lines: Vec<&str> = content.lines().collect();
    let mut i = 0usize;
    while i < lines.len() {
        if lines[i].starts_with("<<<<<<<") {
            let mut ours = Vec::new();
            let mut theirs = Vec::new();
            let mut in_theirs = false;
            i += 1;
            while i < lines.len() && !lines[i].starts_with(">>>>>>>") {
                if lines[i].starts_with("=======") {
                    in_theirs = true;
                } else if !lines[i].starts_with("|||||||") {
                    if in_theirs {
                        theirs.push(lines[i]);
                    } else {
                        ours.push(lines[i]);
                    }
                }
                i += 1;
            }
            hunks.push(ConflictHunk {
                ours: ours.join("\n"),
                theirs: theirs.join("\n"),
            });
        }
        i += 1;
    }
    hunks
}

pub fn resolve_conflict_in_text(content: &str, take_ours: bool) -> String {
    let mut out = Vec::new();
    let mut state = 0u8; // 0 = normal, 1 = ours, 2 = theirs
    for line in content.lines() {
        if line.starts_with("<<<<<<<") {
            state = 1;
        } else if line.starts_with("|||||||") && state == 1 {
            // diff3 base section skipped
        } else if line.starts_with("=======") && state == 1 {
            state = 2;
        } else if line.starts_with(">>>>>>>") && state != 0 {
            state = 0;
        } else if state == 0 || (state == 1 && take_ours) || (state == 2 && !take_ours) {
            out.push(line);
        }
    }
    let mut joined = out.join("\n");
    if content.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

pub async fn list_conflicted_files(workspace: &Path) -> Vec<String> {
    let Ok(bytes) = git(workspace, &["diff", "--name-only", "--diff-filter=U", "-z"]).await else {
        return Vec::new();
    };
    bytes
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

pub async fn resolve_file_conflicts(
    workspace: &Path,
    rel_path: &str,
    take_ours: bool,
) -> Result<()> {
    let safe_rel = workspace_relative_path(workspace, rel_path)
        .context("Invalid workspace file path")?;
    let full = workspace.join(&safe_rel);
    let raw = tokio::fs::read_to_string(&full).await?;
    let resolved = resolve_conflict_in_text(&raw, take_ours);
    tokio::fs::write(&full, resolved).await?;
    let _ = git(workspace, &["add", "--", &safe_rel]).await?;
    Ok(())
}

pub fn resolve_single_conflict_hunk(
    content: &str,
    hunk_index: usize,
    choice: ConflictResolutionChoice,
) -> String {
    let mut out = Vec::new();
    let lines: Vec<&str> = content.lines().collect();
    let mut i = 0usize;
    let mut seen_hunks = 0usize;
    while i < lines.len() {
        if lines[i].starts_with("<<<<<<<") {
            let start = i;
            let mut ours = Vec::new();
            let mut theirs = Vec::new();
            let mut in_theirs = false;
            i += 1;
            while i < lines.len() && !lines[i].starts_with(">>>>>>>") {
                if lines[i].starts_with("=======") {
                    in_theirs = true;
                } else if !lines[i].starts_with("|||||||") {
                    if in_theirs {
                        theirs.push(lines[i]);
                    } else {
                        ours.push(lines[i]);
                    }
                }
                i += 1;
            }
            if seen_hunks == hunk_index {
                match choice {
                    ConflictResolutionChoice::Ours => out.extend(ours),
                    ConflictResolutionChoice::Theirs => out.extend(theirs),
                    ConflictResolutionChoice::Both => {
                        out.extend(ours);
                        out.extend(theirs);
                    }
                }
            } else {
                let end = i.min(lines.len().saturating_sub(1));
                out.extend_from_slice(&lines[start..=end]);
            }
            seen_hunks += 1;
        } else {
            out.push(lines[i]);
        }
        i += 1;
    }
    let mut joined = out.join("\n");
    if content.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

pub async fn resolve_file_conflict_hunk(
    workspace: &Path,
    rel_path: &str,
    hunk_index: usize,
    choice: ConflictResolutionChoice,
) -> Result<usize> {
    let safe_rel = workspace_relative_path(workspace, rel_path)
        .context("Invalid workspace file path")?;
    let full = workspace.join(&safe_rel);
    let raw = tokio::fs::read_to_string(&full).await?;
    let resolved = resolve_single_conflict_hunk(&raw, hunk_index, choice);
    let remaining = parse_conflict_hunks(&resolved).len();
    tokio::fs::write(&full, &resolved).await?;
    if remaining == 0 {
        let _ = git(workspace, &["add", "--", &safe_rel]).await?;
    }
    Ok(remaining)
}

pub async fn list_stashes(workspace: &Path) -> Vec<GitStashEntry> {
    let Ok(bytes) = git(workspace, &["stash", "list", "--format=%gd\t%gs"]).await else {
        return Vec::new();
    };
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| {
            let (r, msg) = line.split_once('\t')?;
            Some(GitStashEntry {
                reference: r.trim().to_string(),
                message: msg.trim().to_string(),
            })
        })
        .collect()
}

pub async fn stash_push(workspace: &Path, message: &str) -> Result<String> {
    let args: Vec<&str> = if message.trim().is_empty() {
        vec!["stash", "push", "-u"]
    } else {
        vec!["stash", "push", "-u", "-m", message.trim()]
    };
    let bytes = git(workspace, &args).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn stash_pop(workspace: &Path, reference: &str) -> Result<String> {
    let args: Vec<&str> = if reference.trim().is_empty() {
        vec!["stash", "pop"]
    } else {
        vec!["stash", "pop", reference.trim()]
    };
    let bytes = git(workspace, &args).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn stash_drop(workspace: &Path, reference: &str) -> Result<String> {
    let r = if reference.trim().is_empty() {
        "stash@{0}"
    } else {
        reference.trim()
    };
    let bytes = git(workspace, &["stash", "drop", r]).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn list_recent_commits(workspace: &Path, limit: usize) -> Vec<GitCommitEntry> {
    let max_n = limit.clamp(1, 50).to_string();
    let Ok(bytes) = git(
        workspace,
        &["log", "-n", &max_n, "--format=%H\t%h\t%s\t%an\t%cs"],
    )
    .await
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.splitn(5, '\t').collect();
            if parts.len() < 5 {
                return None;
            }
            Some(GitCommitEntry {
                hash: parts[0].to_string(),
                short_hash: parts[1].to_string(),
                subject: parts[2].to_string(),
                author: parts[3].to_string(),
                date: parts[4].to_string(),
            })
        })
        .collect()
}

pub async fn revert_commit(workspace: &Path, hash: &str) -> Result<String> {
    let clean = hash.trim();
    anyhow::ensure!(!clean.is_empty(), "Missing commit hash");
    let bytes = git(workspace, &["revert", "--no-edit", clean]).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn cherry_pick_commit(workspace: &Path, hash: &str) -> Result<String> {
    let clean = hash.trim();
    anyhow::ensure!(!clean.is_empty(), "Missing commit hash");
    let bytes = git(workspace, &["cherry-pick", clean]).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn undo_last_commit_soft(workspace: &Path) -> Result<String> {
    let bytes = git(workspace, &["reset", "--soft", "HEAD~1"]).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn amend_commit(workspace: &Path, message: &str) -> Result<String> {
    let clean = message.trim();
    let args: Vec<&str> = if clean.is_empty() {
        vec!["commit", "--amend", "--no-edit"]
    } else {
        vec!["commit", "--amend", "-m", clean]
    };
    let bytes = git(workspace, &args).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn stash_show_diff(workspace: &Path, reference: &str) -> Result<String> {
    let r = if reference.trim().is_empty() {
        "stash@{0}"
    } else {
        reference.trim()
    };
    let bytes = git(workspace, &["stash", "show", "-p", r]).await?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

/// Extracts changed symbol names and approximate hunk target line numbers from a unified diff.
pub fn extract_diff_symbols(diff: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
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
                if !sym.is_empty() && !out.iter().any(|(s, _)| s == sym) {
                    out.push((sym.chars().take(60).collect(), target_line));
                }
            }
        }
    }
    out
}

/// Saves inline edits to a workspace-relative file safely (no path escape outside workspace).
pub async fn save_review_file_content(
    workspace: &Path,
    rel_path: &str,
    content: &str,
) -> Result<()> {
    let clean = rel_path.trim().trim_start_matches('/');
    anyhow::ensure!(
        !clean.is_empty() && !clean.contains(".."),
        "Invalid workspace-relative path '{rel_path}'"
    );
    let target = workspace.join(clean);
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(&target, content).await?;
    Ok(())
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
            let path = after
                .split_whitespace()
                .nth(1)
                .map(|p| p.strip_prefix("b/").unwrap_or(p))
                .unwrap_or("unknown")
                .to_string();
            current_path = Some(path);
        }
        current_buf.push_str(line);
        current_buf.push('\n');
    }
    if let Some(prev) = current_path {
        out.push((prev, current_buf));
    }
    out
}

pub fn workspace_relative_path(workspace: &Path, file: &str) -> Option<String> {
    // Git may emit either separator on Windows, while rooted paths without a
    // drive letter are not considered absolute by `std::path::Path` there.
    // Normalize lexically before validating containment so the same contract
    // applies on every platform.
    let normalize = |value: &str| value.replace('\\', "/");
    let workspace = normalize(&workspace.to_string_lossy());
    let workspace = workspace.trim_end_matches('/');
    let file = normalize(file);
    let file = if file.starts_with('/') {
        if workspace.is_empty() {
            file.strip_prefix('/').unwrap_or(&file)
        } else if file == workspace {
            ""
        } else {
            file.strip_prefix(&format!("{workspace}/"))?
        }
    } else {
        file.as_str()
    };
    let mut parts = Vec::new();
    for component in file.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

async fn git(workspace: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = git_output(workspace, args, GIT_LIST_LIMIT).await?;
    if output.truncated {
        bail!("Git output exceeds 16 MiB");
    }
    Ok(output.bytes)
}

async fn capture_prefix(
    mut reader: impl AsyncRead + Unpin,
    limit: usize,
) -> std::io::Result<CapturedOutput> {
    let mut bytes = Vec::with_capacity(limit.min(8192));
    let mut truncated = false;
    let mut contains_nul = false;
    let mut buffer = [0; 8192];
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        let retained = count.min(limit - bytes.len());
        bytes.extend_from_slice(&buffer[..retained]);
        truncated |= retained < count;
        contains_nul |= buffer[..count].contains(&0);
    }
    Ok(CapturedOutput {
        bytes,
        truncated,
        contains_nul,
    })
}

async fn git_output(
    workspace: &Path,
    args: &[&str],
    stdout_limit: usize,
) -> Result<CapturedOutput> {
    tokio::time::timeout(git_timeout(), async {
        let mut child = Command::new("git")
            .args(["--no-pager", "-c", "color.ui=false"])
            .args(args)
            .current_dir(workspace)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("Git could not be started")?;
        let stdout = child.stdout.take().context("Git stdout unavailable")?;
        let stderr = child.stderr.take().context("Git stderr unavailable")?;
        let (stdout, stderr, status) = tokio::try_join!(
            capture_prefix(stdout, stdout_limit),
            capture_prefix(stderr, GIT_STDERR_LIMIT),
            child.wait(),
        )
        .context("Git process output unavailable")?;
        if !status.success() {
            let mut diagnostic = String::from_utf8_lossy(&stderr.bytes).into_owned();
            if stderr.truncated {
                diagnostic.push_str("\n[Git diagnostics truncated at 64 KiB]");
            }
            bail!("Git exited with {status}: {}", diagnostic.trim());
        }
        Ok(stdout)
    })
    .await
    .context("Git timed out; refresh to retry")?
}
pub async fn branch_diff_base(workspace: &Path) -> Option<String> {
    let (branches, active) = branch_state(workspace).await;
    for candidate in ["main", "master"] {
        if candidate != active && branches.iter().any(|b| b == candidate) {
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
    let args: Vec<&str> = match mode {
        ReviewMode::Unstaged => vec![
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
    let files: Vec<_> = bytes
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect();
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
            let mut args = vec!["diff", "--no-ext-diff", "--no-textconv", "--no-color"];
            if ignore_whitespace {
                args.push("-w");
            }
            if mode == ReviewMode::Staged {
                args.push("--cached");
            } else if mode == ReviewMode::Branch {
                args.push(branch_range.as_deref().unwrap_or("HEAD~1..HEAD"));
            }
            args.extend(["--", path]);
            let output = git_output(workspace, &args, PREVIEW_LIMIT + 1).await?;
            if output.contains_nul {
                BINARY_PREVIEW.into()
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
    Ok(ReviewSnapshot {
        files,
        conflicts,
        conflict_hunks,
        selected,
        diff,
    })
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

async fn read_file_preview(file: tokio::fs::File) -> Result<String> {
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
            });
            new_line += 1;
        } else if let Some(rest) = line.strip_prefix('-') {
            active.lines.push(DiffLine {
                kind: DiffLineKind::Removed,
                old_line: Some(old_line),
                new_line: None,
                text: rest.to_string(),
            });
            old_line += 1;
        } else if let Some(rest) = line.strip_prefix(' ') {
            active.lines.push(DiffLine {
                kind: DiffLineKind::Context,
                old_line: Some(old_line),
                new_line: Some(new_line),
                text: rest.to_string(),
            });
            old_line += 1;
            new_line += 1;
        } else if line.starts_with("\\ No newline") {
            // Preserve patch correctness without advancing line numbers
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

pub fn format_pr_feedback_prompt(pr: &PrStatusSummary) -> String {
    let mut prompt = format!(
        "Please inspect PR #{} ({}, state: {}) — checks: {} passed, {} failed, {} pending.",
        pr.number, pr.title, pr.state, pr.checks_passed, pr.checks_failed, pr.checks_pending
    );
    if !pr.review_comments.is_empty() {
        prompt.push_str("\n\nReview comments:\n");
        for c in &pr.review_comments {
            prompt.push_str(&format!("- {c}\n"));
        }
    }
    prompt
}

pub async fn fetch_pr_status(workspace: &Path) -> Option<PrStatusSummary> {
    let output = tokio::time::timeout(
        Duration::from_secs(12),
        Command::new("gh")
            .args([
                "pr",
                "view",
                "--json",
                "number,title,url,state,statusCheckRollup,comments",
            ])
            .current_dir(workspace)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let number = json.get("number")?.as_u64()?;
    let title = json
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let url = json
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let state = json
        .get("state")
        .and_then(|v| v.as_str())
        .unwrap_or("OPEN")
        .to_string();

    let mut checks_passed = 0usize;
    let mut checks_failed = 0usize;
    let mut checks_pending = 0usize;
    if let Some(checks) = json.get("statusCheckRollup").and_then(|v| v.as_array()) {
        for c in checks {
            let conclusion = c
                .get("conclusion")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            let st = c
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            if matches!(conclusion.as_str(), "SUCCESS" | "NEUTRAL" | "SKIPPED") {
                checks_passed += 1;
            } else if matches!(
                conclusion.as_str(),
                "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
            ) {
                checks_failed += 1;
            } else if !st.is_empty() || !conclusion.is_empty() {
                checks_pending += 1;
            }
        }
    }

    let review_comments = json
        .get("comments")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let author = c
                        .get("author")
                        .and_then(|a| a.get("login"))
                        .and_then(|l| l.as_str())
                        .unwrap_or("reviewer");
                    let body = c.get("body").and_then(|b| b.as_str())?.trim();
                    (!body.is_empty()).then(|| format!("@{author}: {body}"))
                })
                .take(8)
                .collect()
        })
        .unwrap_or_default();

    Some(PrStatusSummary {
        number,
        title,
        url,
        state,
        checks_passed,
        checks_failed,
        checks_pending,
        review_comments,
    })
}

pub async fn diff_for_ai_summary(workspace: &Path) -> Result<String> {
    let staged = git_output(
        workspace,
        &["diff", "--cached", "--no-ext-diff", "--no-color"],
        64 * 1024,
    )
    .await?;
    let bytes = if staged.bytes.is_empty() {
        git_output(
            workspace,
            &["diff", "--no-ext-diff", "--no-color"],
            64 * 1024,
        )
        .await?
        .bytes
    } else {
        staged.bytes
    };
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn format_review_comments_prompt(comments: &[ReviewComment]) -> String {
    let mut out = String::from(
        "Please inspect and address the following inline diff review comments:\n",
    );
    for comment in comments {
        let snippet = comment.line_content.trim();
        out.push_str(&format!(
            "\n- {}:{} (`{}`): {}",
            comment.file_path, comment.line_number, snippet, comment.body
        ));
    }
    out
}

pub async fn branch_state(workspace: &Path) -> (Vec<String>, String) {
    let ws = workspace.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let branches = pi_agent_core::worktree::list_branches(&ws).unwrap_or_default();
        let active = pi_agent_core::worktree::current_branch(&ws).unwrap_or_default();
        (branches, active)
    })
    .await
    .unwrap_or_default()
}

pub async fn switch_branch(workspace: &Path, branch: String) -> Result<()> {
    let ws = workspace.to_path_buf();
    tokio::task::spawn_blocking(move || pi_agent_core::worktree::checkout_branch(&ws, &branch))
        .await
        .context("Branch switch task panicked")?
}

pub async fn stage_file(workspace: &Path, rel_path: &str) -> Result<()> {
    let clean = workspace_relative_path(workspace, rel_path)
        .context("Invalid workspace file path")?;
    git(workspace, &["add", "--", &clean]).await?;
    Ok(())
}

pub async fn unstage_file(workspace: &Path, rel_path: &str) -> Result<()> {
    let clean = workspace_relative_path(workspace, rel_path)
        .context("Invalid workspace file path")?;
    if git(workspace, &["reset", "-q", "HEAD", "--", &clean])
        .await
        .is_err()
    {
        git(workspace, &["rm", "--cached", "-q", "--", &clean]).await?;
    }
    Ok(())
}

pub async fn discard_file(workspace: &Path, rel_path: &str, mode: ReviewMode) -> Result<()> {
    let clean = workspace_relative_path(workspace, rel_path)
        .context("Invalid workspace file path")?;
    match mode {
        ReviewMode::Untracked => {
            let full = workspace.join(&clean);
            let root = tokio::fs::canonicalize(workspace).await?;
            let canon = tokio::fs::canonicalize(&full).await?;
            if !canon.starts_with(&root) {
                bail!("File resolves outside workspace");
            }
            if tokio::fs::metadata(&canon).await?.is_dir() {
                tokio::fs::remove_dir_all(&canon).await?;
            } else {
                tokio::fs::remove_file(&canon).await?;
            }
        }
        ReviewMode::Staged => {
            let _ = unstage_file(workspace, &clean).await;
            let _ = git(workspace, &["checkout", "--", &clean]).await;
        }
        ReviewMode::Unstaged => {
            git(workspace, &["checkout", "--", &clean]).await?;
        }
        ReviewMode::Branch => {
            anyhow::bail!("Branch comparison diffs cannot be discarded as working-tree files");
        }
    }
    Ok(())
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

    tokio::time::timeout(git_timeout(), async {
        let mut child = Command::new("git")
            .args(&args)
            .current_dir(workspace)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("Git could not be started")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(patch.as_bytes()).await?;
            stdin.shutdown().await?;
        }
        let output = child.wait_with_output().await?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            bail!("git apply failed: {err}");
        }
        Ok(())
    })
    .await
    .context("Git apply timed out")?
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
            let base = if let Some(custom) = custom_base_ref.map(str::trim).filter(|s| !s.is_empty()) {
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

pub async fn commit_staged(workspace: &Path, message: &str) -> Result<String> {
    let msg = message.trim();
    if msg.is_empty() {
        bail!("Commit message cannot be empty");
    }
    let out = git(workspace, &["commit", "-m", msg]).await?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

pub async fn push_current_branch(workspace: &Path) -> Result<String> {
    match git(workspace, &["push"]).await {
        Ok(out) => Ok(String::from_utf8_lossy(&out).trim().to_string()),
        Err(_) => {
            let (_, active) = branch_state(workspace).await;
            if active.is_empty() {
                bail!("Unable to determine active branch for git push");
            }
            let out = git(workspace, &["push", "-u", "origin", &active]).await?;
            Ok(String::from_utf8_lossy(&out).trim().to_string())
        }
    }
}

pub async fn create_pull_request(workspace: &Path, title: &str, body: &str) -> Result<String> {
    let mut args = vec!["pr", "create"];
    let title_trimmed = title.trim();
    if title_trimmed.is_empty() {
        args.push("--fill");
    } else {
        args.extend(["--title", title_trimmed, "--body", body.trim()]);
    }
    tokio::time::timeout(Duration::from_secs(30), async {
        let output = Command::new("gh")
            .args(&args)
            .current_dir(workspace)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output()
            .await
            .context("Failed to execute `gh` CLI (ensure GitHub CLI is installed)")?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            bail!("`gh pr create` failed: {stderr}");
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    })
    .await
    .context("gh pr create timed out")?
}

fn preview(mut bytes: Vec<u8>) -> String {
    if bytes.contains(&0) {
        return BINARY_PREVIEW.into();
    }
    let truncated = bytes.len() > PREVIEW_LIMIT;
    bytes.truncate(PREVIEW_LIMIT);
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        text.push_str("\n[Preview truncated at 1 MiB]");
    }
    text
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

fn collapse_word_spans(raw: Vec<(&str, bool)>) -> Vec<DiffWordSpan> {
    let mut out: Vec<DiffWordSpan> = Vec::new();
    for (txt, changed) in raw {
        if txt.is_empty() {
            continue;
        }
        if let Some(last) = out.last_mut().filter(|s| s.changed == changed) {
            last.text.push_str(txt);
        } else {
            out.push(DiffWordSpan {
                text: txt.to_string(),
                changed,
            });
        }
    }
    out
}

/// Computes word-level inline diff spans between an old and new line pair.
pub fn compute_word_diff_pair(old_line: &str, new_line: &str) -> (Vec<DiffWordSpan>, Vec<DiffWordSpan>) {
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

    let build = |tokens: &[&str]| -> Vec<DiffWordSpan> {
        let mut items = Vec::with_capacity(tokens.len());
        let mid_end = tokens.len().saturating_sub(suffix);
        for (idx, &tok) in tokens.iter().enumerate() {
            let changed = idx >= prefix && idx < mid_end;
            items.push((tok, changed));
        }
        collapse_word_spans(items)
    };

    (build(&a), build(&b))
}

pub fn is_previewable_image_path(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

pub async fn load_git_head_image_bytes(workspace: &Path, rel_path: &str) -> Option<Vec<u8>> {
    let spec = format!("HEAD:{rel_path}");
    let out = tokio::process::Command::new("git")
        .args(["show", &spec])
        .current_dir(workspace)
        .output()
        .await
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() || out.stdout.len() > 4 * 1024 * 1024 {
        return None;
    }
    Some(out.stdout)
}

pub async fn load_working_image_bytes(workspace: &Path, rel_path: &str) -> Option<Vec<u8>> {
    let root = tokio::fs::canonicalize(workspace).await.ok()?;
    let target = tokio::fs::canonicalize(root.join(rel_path)).await.ok()?;
    if !target.starts_with(&root) {
        return None;
    }
    let meta = tokio::fs::metadata(&target).await.ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    tokio::fs::read(&target).await.ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitBlameLine {
    pub line_no: usize,
    pub commit_short: String,
    pub author: String,
    pub summary: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitGraphEntry {
    pub graph_prefix: String,
    pub hash: String,
    pub refs: String,
    pub subject: String,
    pub date: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitReflogEntry {
    pub hash: String,
    pub selector: String,
    pub action: String,
    pub relative_time: String,
}

pub async fn git_blame_file(
    workspace: &Path,
    rel_path: &str,
    max_lines: usize,
) -> Result<Vec<GitBlameLine>> {
    let bytes = git(
        workspace,
        &["blame", "--line-porcelain", "--", rel_path],
    )
    .await?;
    let raw = String::from_utf8_lossy(&bytes);
    let mut out = Vec::new();
    let mut cur_hash = String::new();
    let mut cur_line_no = 0usize;
    let mut cur_author = String::new();
    let mut cur_summary = String::new();
    for line in raw.lines() {
        if out.len() >= max_lines {
            break;
        }
        if let Some(code) = line.strip_prefix('\t') {
            out.push(GitBlameLine {
                line_no: cur_line_no.max(out.len() + 1),
                commit_short: cur_hash.chars().take(7).collect(),
                author: if cur_author.is_empty() {
                    "unknown".into()
                } else {
                    cur_author.clone()
                },
                summary: cur_summary.clone(),
                text: code.to_string(),
            });
            continue;
        }
        if let Some(author) = line.strip_prefix("author ") {
            cur_author = author.trim().to_string();
        } else if let Some(summary) = line.strip_prefix("summary ") {
            cur_summary = summary.trim().to_string();
        } else {
            let mut parts = line.split_whitespace();
            if let (Some(hash), Some(_orig), Some(final_ln)) =
                (parts.next(), parts.next(), parts.next())
            {
                if hash.len() >= 7 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
                    cur_hash = hash.to_string();
                    cur_line_no = final_ln.parse::<usize>().unwrap_or(0);
                }
            }
        }
    }
    Ok(out)
}

pub async fn git_commit_graph(workspace: &Path, limit: usize) -> Result<Vec<GitGraphEntry>> {
    let count_arg = format!("-{}", limit.clamp(1, 100));
    let bytes = git(
        workspace,
        &[
            "log",
            "--graph",
            "--all",
            "--decorate",
            &count_arg,
            "--format=tformat:%x1f%h%x1f%D%x1f%s%x1f%cr",
        ],
    )
    .await?;
    let raw = String::from_utf8_lossy(&bytes);
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut segs = line.splitn(5, '\x1f');
        let prefix = segs.next().unwrap_or("").trim_end().to_string();
        let hash = segs.next().unwrap_or("").trim().to_string();
        let refs = segs.next().unwrap_or("").trim().to_string();
        let subject = segs.next().unwrap_or("").trim().to_string();
        let date = segs.next().unwrap_or("").trim().to_string();
        if !prefix.is_empty() || !hash.is_empty() {
            out.push(GitGraphEntry {
                graph_prefix: prefix,
                hash,
                refs,
                subject,
                date,
            });
        }
    }
    Ok(out)
}

pub async fn git_reflog(workspace: &Path, limit: usize) -> Result<Vec<GitReflogEntry>> {
    let count_arg = format!("-{}", limit.clamp(1, 100));
    let bytes = git(
        workspace,
        &["reflog", &count_arg, "--format=%h%x1f%gd%x1f%gs%x1f%cr"],
    )
    .await?;
    let raw = String::from_utf8_lossy(&bytes);
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut segs = line.splitn(4, '\x1f');
        let Some(hash) = segs.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        out.push(GitReflogEntry {
            hash: hash.to_string(),
            selector: segs.next().unwrap_or("").trim().to_string(),
            action: segs.next().unwrap_or("").trim().to_string(),
            relative_time: segs.next().unwrap_or("").trim().to_string(),
        });
    }
    Ok(out)
}

pub async fn git_reset_to_ref(
    workspace: &Path,
    target_ref: &str,
    soft: bool,
) -> Result<String> {
    let mode = if soft { "--soft" } else { "--mixed" };
    let clean = target_ref.trim();
    anyhow::ensure!(
        !clean.is_empty() && !clean.starts_with('-'),
        "Invalid git ref target"
    );
    git(workspace, &["reset", mode, clean]).await?;
    Ok(format!("git reset {mode} {clean}"))
}

pub fn build_ai_bisect_prompt(good_ref: &str, test_cmd: &str) -> String {
    let good = if good_ref.trim().is_empty() {
        "HEAD~10"
    } else {
        good_ref.trim()
    };
    let test = if test_cmd.trim().is_empty() {
        "cargo test (or the project's primary test/check command)"
    } else {
        test_cmd.trim()
    };
    format!(
        "Run an automated `git bisect` session to pinpoint the regression commit.\n\
         1. Inspect `git status --short` first so we do not lose uncommitted work.\n\
         2. Start `git bisect start HEAD {good}`.\n\
         3. Run the verification command `{test}` (either step-by-step or via `git bisect run`).\n\
         4. Once the offending commit hash is identified, inspect `git show <bad_commit>`, run `git bisect reset` to return to HEAD, and report the exact commit, author, changed files, and root cause."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn oversized_git_output_is_rejected_instead_of_retained() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path();
        git(workspace, &["init", "-q"]).await.unwrap();
        tokio::fs::write(
            workspace.join("oversized.txt"),
            vec![b'x'; 16 * 1_048_576 + 1],
        )
        .await
        .unwrap();
        git(workspace, &["add", "--", "oversized.txt"])
            .await
            .unwrap();
        match git(workspace, &["show", ":oversized.txt"]).await {
            Ok(bytes) => panic!(
                "retained {} bytes instead of rejecting the output",
                bytes.len()
            ),
            Err(error) => assert!(
                error.to_string().contains("Git output exceeds 16 MiB"),
                "{error:#}"
            ),
        }
    }

    #[tokio::test]
    async fn large_git_diff_drains_output_and_keeps_only_the_preview_prefix() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path();
        git(workspace, &["init", "-q"]).await.unwrap();
        let path = workspace.join("large.txt");
        tokio::fs::write(&path, vec![b'a'; PREVIEW_LIMIT + 4096])
            .await
            .unwrap();
        git(workspace, &["add", "--", "large.txt"]).await.unwrap();
        tokio::fs::write(&path, vec![b'b'; PREVIEW_LIMIT + 4096])
            .await
            .unwrap();
        let output = git_output(
            workspace,
            &["diff", "--no-ext-diff", "--no-textconv", "--", "large.txt"],
            PREVIEW_LIMIT + 1,
        )
        .await
        .unwrap();
        assert_eq!(output.bytes.len(), PREVIEW_LIMIT + 1);
        assert!(output.truncated);
        let snapshot = snapshot(workspace, ReviewMode::Unstaged, None)
            .await
            .unwrap();
        assert_eq!(snapshot.files, vec!["large.txt"]);
        assert_eq!(snapshot.selected.as_deref(), Some("large.txt"));
        assert!(snapshot.diff.ends_with("[Preview truncated at 1 MiB]"));
        assert!(snapshot.diff.len() < PREVIEW_LIMIT + 64);
    }

    #[tokio::test]
    async fn late_nul_in_git_output_retains_the_binary_preview_classification() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path();
        git(workspace, &["init", "-q"]).await.unwrap();
        let path = workspace.join("late-binary.dat");
        tokio::fs::write(&path, b"before\n").await.unwrap();
        git(workspace, &["add", "--", "late-binary.dat"])
            .await
            .unwrap();
        let mut contents = vec![b'x'; PREVIEW_LIMIT + 4096];
        contents.push(0);
        contents.extend_from_slice(b"tail\n");
        tokio::fs::write(&path, contents).await.unwrap();
        let snapshot = snapshot(workspace, ReviewMode::Unstaged, None)
            .await
            .unwrap();
        assert!(
            snapshot.diff == "Binary file; text preview unavailable.",
            "late NUL was omitted from classification (preview has {} bytes)",
            snapshot.diff.len()
        );
    }

    #[tokio::test]
    async fn file_growth_after_metadata_check_cannot_expand_the_preview_read() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("growing.txt");
        tokio::fs::write(&path, b"small").await.unwrap();
        let file = tokio::fs::File::open(&path).await.unwrap();
        assert!(file.metadata().await.unwrap().len() < PREVIEW_LIMIT as u64);
        tokio::fs::write(&path, vec![b'x'; PREVIEW_LIMIT + 4096])
            .await
            .unwrap();
        let text = read_file_preview(file).await.unwrap();
        assert!(text.starts_with("xxxx"));
        assert!(text.ends_with("[Preview truncated at 1 MiB]"));
        assert!(text.len() < PREVIEW_LIMIT + 64);
    }

    #[tokio::test]
    async fn reads_staged_unstaged_and_preserves_list_on_preview_failure() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path();
        git(workspace, &["init", "-q"]).await.unwrap();
        tokio::fs::write(workspace.join("file with space.txt"), "before\n")
            .await
            .unwrap();
        git(workspace, &["add", "--", "file with space.txt"])
            .await
            .unwrap();
        git(
            workspace,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-qm",
                "fixture",
            ],
        )
        .await
        .unwrap();
        tokio::fs::write(workspace.join("file with space.txt"), "after\n")
            .await
            .unwrap();
        let unstaged = snapshot(workspace, ReviewMode::Unstaged, None)
            .await
            .unwrap();
        assert_eq!(unstaged.files, vec!["file with space.txt"]);
        assert!(unstaged.diff.contains("+after"));
        assert!(snapshot(workspace, ReviewMode::Staged, None)
            .await
            .unwrap()
            .files
            .is_empty());
        git(workspace, &["add", "--", "file with space.txt"])
            .await
            .unwrap();
        assert!(snapshot(workspace, ReviewMode::Staged, None)
            .await
            .unwrap()
            .diff
            .contains("+after"));
        tokio::fs::write(workspace.join("readable.txt"), "readable")
            .await
            .unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(workspace.join("missing"), workspace.join("broken"))
                .unwrap();
            let broken = snapshot(workspace, ReviewMode::Untracked, Some("broken".into()))
                .await
                .unwrap();
            assert!(broken.files.contains(&"readable.txt".to_owned()));
            assert!(broken.diff.contains("Preview unavailable"));
        }
        let readable = snapshot(
            workspace,
            ReviewMode::Untracked,
            Some("readable.txt".into()),
        )
        .await
        .unwrap();
        assert_eq!(readable.diff, "readable");
    }
    #[tokio::test]
    async fn non_repository_is_an_error_not_a_clean_tree() {
        let directory = tempfile::tempdir().unwrap();
        assert!(snapshot(directory.path(), ReviewMode::Unstaged, None)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn explicit_missing_selection_does_not_fall_back_to_another_file() {
        let directory = tempfile::tempdir().unwrap();
        git(directory.path(), &["init", "-q"]).await.unwrap();
        git(
            directory.path(),
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--allow-empty",
                "-qm",
                "fixture",
            ],
        )
        .await
        .unwrap();
        tokio::fs::write(directory.path().join("actual.txt"), "changed\n")
            .await
            .unwrap();
        git(directory.path(), &["add", "actual.txt"]).await.unwrap();
        let snapshot = snapshot(
            directory.path(),
            ReviewMode::Staged,
            Some("missing.txt".into()),
        )
        .await
        .unwrap();
        assert_eq!(snapshot.files, vec!["actual.txt"]);
        assert!(snapshot.selected.is_none());
        assert!(snapshot.diff.is_empty());
    }

    #[test]
    fn file_targets_are_repository_relative_and_cannot_escape_the_workspace() {
        let workspace = Path::new("/workspace");
        for file in [
            "src/file.rs",
            "./src/file.rs",
            "/workspace/src/file.rs",
            "src/../src/file.rs",
        ] {
            assert_eq!(
                workspace_relative_path(workspace, file).as_deref(),
                Some("src/file.rs")
            );
        }
        for file in [
            "",
            ".",
            "../file.rs",
            "/elsewhere/file.rs",
            "src/../../file.rs",
        ] {
            assert!(workspace_relative_path(workspace, file).is_none());
        }
    }
    #[test]
    fn binary_and_large_previews_are_explicit() {
        assert!(preview(vec![0]).contains("Binary"));
        assert!(preview(vec![b'a'; 1_048_577]).ends_with("[Preview truncated at 1 MiB]"));
    }

    #[test]
    fn parse_unified_diff_tracks_line_numbers_and_hunk_headers() {
        let diff = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,4 +10,5 @@ fn demo() {
 let a = 1;
-let b = 2;
+let b = 20;
+let c = 30;
 let d = 4;
";
        let hunks = parse_unified_diff(diff);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].lines.len(), 5);
        assert_eq!(hunks[0].lines[0].kind, DiffLineKind::Context);
        assert_eq!(hunks[0].lines[0].new_line, Some(10));
        assert_eq!(hunks[0].lines[1].kind, DiffLineKind::Removed);
        assert_eq!(hunks[0].lines[1].old_line, Some(11));
        assert_eq!(hunks[0].lines[2].kind, DiffLineKind::Added);
        assert_eq!(hunks[0].lines[2].new_line, Some(11));
        assert_eq!(hunks[0].lines[3].new_line, Some(12));
        assert_eq!(hunks[0].lines[4].new_line, Some(13));

        let patch = build_hunk_patch("src/lib.rs", &hunks[0]);
        assert!(patch.contains("--- a/src/lib.rs"));
        assert!(patch.contains("+++ b/src/lib.rs"));
        assert!(patch.contains("+let b = 20;"));
    }

    #[test]
    fn format_review_comments_prompt_formats_cleanly() {
        let formatted = format_review_comments_prompt(&[ReviewComment {
            id: "1".into(),
            file_path: "src/main.rs".into(),
            line_number: 42,
            line_content: "let x = foo();".into(),
            body: "Handle error instead of panicking".into(),
        }]);
        assert!(formatted.contains("src/main.rs:42"));
        assert!(formatted.contains("let x = foo();"));
        assert!(formatted.contains("Handle error instead of panicking"));
    }

    #[test]
    fn split_diff_rows_aligns_removed_and_added_lines() {
        let hunks = parse_unified_diff("@@ -1,3 +1,3 @@\n a\n-old\n+new\n c\n");
        let split = build_split_rows(&hunks[0]);
        assert_eq!(split.len(), 3);
        assert_eq!(split[0].left.as_ref().unwrap().text, "a");
        assert_eq!(split[1].left.as_ref().unwrap().text, "old");
        assert_eq!(split[1].right.as_ref().unwrap().text, "new");
        assert_eq!(split[2].right.as_ref().unwrap().text, "c");

        let pr = PrStatusSummary {
            number: 12,
            title: "Fix bug".into(),
            url: "https://example.com/pr/12".into(),
            state: "OPEN".into(),
            checks_passed: 2,
            checks_failed: 1,
            checks_pending: 0,
            review_comments: vec!["@alice: add unit test".into()],
        };
        let prompt = format_pr_feedback_prompt(&pr);
        assert!(prompt.contains("PR #12"));
        assert!(prompt.contains("1 failed"));
        assert!(prompt.contains("@alice: add unit test"));
    }

    #[tokio::test]
    async fn stage_unstage_hunk_and_commit_work_in_temp_repo() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        git(ws, &["init", "-q"]).await.unwrap();
        git(ws, &["config", "user.name", "Test"]).await.unwrap();
        git(ws, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        tokio::fs::write(ws.join("a.txt"), "line1\nline2\nline3\n")
            .await
            .unwrap();
        git(ws, &["add", "--", "a.txt"]).await.unwrap();
        git(ws, &["commit", "-m", "init"]).await.unwrap();

        tokio::fs::write(ws.join("a.txt"), "line1\nline2-edited\nline3\n")
            .await
            .unwrap();
        let snap = snapshot(ws, ReviewMode::Unstaged, None).await.unwrap();
        let hunks = parse_unified_diff(&snap.diff);
        assert_eq!(hunks.len(), 1);
        let patch = build_hunk_patch("a.txt", &hunks[0]);
        apply_hunk_patch(ws, &patch, true, false).await.unwrap();

        let staged = snapshot(ws, ReviewMode::Staged, None).await.unwrap();
        assert_eq!(staged.files, vec!["a.txt"]);

        let commit_out = commit_staged(ws, "update line2").await.unwrap();
        assert!(commit_out.contains("update line2"));

        let conflicted = "top\n<<<<<<< HEAD\nours line\n=======\ntheirs line\n>>>>>>> branch\nbottom\n";
        let hunks = parse_conflict_hunks(conflicted);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].ours, "ours line");
        assert_eq!(hunks[0].theirs, "theirs line");
        assert!(resolve_conflict_in_text(conflicted, true).contains("ours line"));
        assert!(!resolve_conflict_in_text(conflicted, true).contains("theirs line"));
        assert!(resolve_conflict_in_text(conflicted, false).contains("theirs line"));

        tokio::fs::write(ws.join("a.txt"), "dirty\n").await.unwrap();
        let commits = list_recent_commits(ws, 10).await;
        assert!(!commits.is_empty());
        assert_eq!(commits[0].subject, "update line2");

        let _ = stash_push(ws, "wip change").await.unwrap();
        let stashes = list_stashes(ws).await;
        assert_eq!(stashes.len(), 1);
        assert!(stashes[0].message.contains("wip change"));
        let _ = stash_pop(ws, &stashes[0].reference).await.unwrap();
        assert!(list_stashes(ws).await.is_empty());

        discard_file(ws, "a.txt", ReviewMode::Unstaged).await.unwrap();
        assert_eq!(
            tokio::fs::read_to_string(ws.join("a.txt")).await.unwrap(),
            "line1\nline2-edited\nline3\n"
        );

        let (old_spans, new_spans) =
            compute_word_diff_pair("let count = 10;", "let count = 42;");
        assert!(old_spans.iter().any(|s| s.changed && s.text.contains("10")));
        assert!(new_spans.iter().any(|s| s.changed && s.text.contains("42")));
        assert!(is_previewable_image_path("assets/logo.PNG"));
        assert!(!is_previewable_image_path("src/main.rs"));

        let pr_files = parse_pr_diff_files(
            "diff --git a/src/a.rs b/src/a.rs\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/src/b.rs b/src/b.rs\n@@ -1 +1 @@\n-x\n+y\n",
        );
        assert_eq!(pr_files.len(), 2);
        assert_eq!(pr_files[0].0, "src/a.rs");
        assert_eq!(pr_files[1].0, "src/b.rs");

        // Test commit amend & soft undo inside temp git repo
        let _ = commit_staged(ws, "noop check").await;
        tokio::fs::write(ws.join("extra.txt"), "one\n").await.unwrap();
        git(ws, &["add", "extra.txt"]).await.unwrap();
        let _ = commit_staged(ws, "second commit").await.unwrap();
        let amended = amend_commit(ws, "second commit amended").await.unwrap();
        assert!(amended.contains("second commit amended"));
        let _ = undo_last_commit_soft(ws).await.unwrap();
        let after_undo = snapshot(ws, ReviewMode::Staged, None).await.unwrap();
        assert!(after_undo.files.iter().any(|f| f == "extra.txt"));

        let syms = extract_diff_symbols(
            "@@ -10,4 +12,6 @@ pub fn handle_submit() {\n+    println!(\"ok\");\n",
        );
        assert_eq!(syms, vec![("pub fn handle_submit() {".to_string(), 12)]);

        save_review_file_content(ws, "inline_edit.txt", "hello review\n")
            .await
            .unwrap();
        assert_eq!(
            tokio::fs::read_to_string(ws.join("inline_edit.txt"))
                .await
                .unwrap(),
            "hello review\n"
        );
        let head_snap = snapshot_with_base(ws, ReviewMode::Branch, None, Some("HEAD~1"))
            .await
            .unwrap();
        assert!(head_snap.files.iter().any(|f| f == "a.txt"));

        let multi_conflict = "top\n<<<<<<< ours\nA1\n=======\nB1\n>>>>>>> theirs\nmid\n<<<<<<< ours\nA2\n=======\nB2\n>>>>>>> theirs\n";
        let resolved_first = resolve_single_conflict_hunk(multi_conflict, 0, ConflictResolutionChoice::Both);
        assert!(resolved_first.contains("A1\nB1"));
        assert!(resolved_first.contains("<<<<<<< ours\nA2"));

        let hunks = parse_unified_diff("@@ -1,3 +1,3 @@\n ctx\n-old\n+new1\n+new2\n");
        let line_patch = build_line_patch("a.txt", &hunks[0], &[2], false).unwrap();
        assert!(line_patch.contains("+new1"));
        assert!(!line_patch.contains("+new2"));

        let mut st = ReviewState::default();
        assert_eq!(st.diff_version, 0);
        st.set_diff("diff a".into());
        assert_eq!(st.diff_version, 1);
        assert_eq!(st.diff, "diff a");
        st.clear_diff();
        assert_eq!(st.diff_version, 2);
        assert!(st.diff.is_empty());
    }
}
