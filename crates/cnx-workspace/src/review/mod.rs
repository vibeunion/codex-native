use anyhow::{bail, Context, Result};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
};

mod ai_review;
mod analysis;
mod conflicts;
mod diff;
mod git_ops;
mod history;
mod multi_repo;

pub use ai_review::*;
pub use analysis::*;
pub use conflicts::*;
#[cfg(test)]
use diff::read_file_preview;
pub use diff::*;
pub use git_ops::*;
pub use history::*;
pub use multi_repo::*;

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReviewMode {
    #[default]
    Unstaged,
    LastTurn,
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
    pub no_newline_after: bool,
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpstreamSyncStatus {
    pub upstream: String,
    pub ahead: usize,
    pub behind: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitTagEntry {
    pub name: String,
    pub commit: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitSubmoduleEntry {
    pub commit: String,
    pub path: String,
    pub status: char,
    pub describe: String,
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
    pub tags: Vec<GitTagEntry>,
    pub selected: Option<String>,
    pub diff: String,
    pub diff_version: u64,
    pub loading: bool,
    pub error: Option<String>,
    pub generation: u64,
    pub comments: Vec<ReviewComment>,
    pub branches: Vec<String>,
    pub active_branch: String,
    pub upstream_sync: Option<UpstreamSyncStatus>,
    pub pr_status: Option<PrStatusSummary>,
    pub ignore_whitespace: bool,
    pub context_lines: usize,
    pub hide_viewed: bool,
    pub submodules: Vec<GitSubmoduleEntry>,
    pub viewed_files: std::collections::HashSet<String>,
    pub active_hunk_index: usize,
    pub total_additions: usize,
    pub total_deletions: usize,
}

impl ReviewState {
    pub fn effective_context_lines(&self) -> usize {
        if self.context_lines == 0 {
            3
        } else {
            self.context_lines
        }
    }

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
    pub sig_status: String,
}
pub struct ReviewSnapshot {
    pub files: Vec<String>,
    pub conflicts: Vec<String>,
    pub conflict_hunks: std::collections::HashMap<String, Vec<ConflictHunk>>,
    pub selected: Option<String>,
    pub diff: String,
    pub total_additions: usize,
    pub total_deletions: usize,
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

fn has_windows_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn strip_workspace_prefix<'a>(file: &'a str, workspace: &str) -> Option<&'a str> {
    if workspace.is_empty() {
        return None;
    }
    if file == workspace {
        return Some("");
    }
    if let Some(rest) = file
        .strip_prefix(workspace)
        .and_then(|r| r.strip_prefix('/'))
    {
        return Some(rest);
    }
    // Windows drive letters may differ in ASCII case (`c:/repo` vs `C:/repo`).
    if has_windows_drive_prefix(file)
        && has_windows_drive_prefix(workspace)
        && file.len() > workspace.len()
        && file.as_bytes()[0].eq_ignore_ascii_case(&workspace.as_bytes()[0])
        && file.is_char_boundary(workspace.len())
        && file[1..workspace.len()] == workspace[1..]
    {
        return file[workspace.len()..].strip_prefix('/');
    }
    None
}

pub fn workspace_relative_path(workspace: &Path, file: &str) -> Option<String> {
    // Git may emit either separator on Windows, while rooted paths without a
    // drive letter are not considered absolute by `std::path::Path` there.
    // Normalize lexically before validating containment so the same contract
    // applies on every platform.
    if file.contains('\0') {
        return None;
    }
    let normalize = |value: &str| value.replace('\\', "/");
    let workspace = normalize(&workspace.to_string_lossy());
    let workspace = workspace.trim_end_matches('/');
    let file = normalize(file);
    let file = if file.starts_with("//") {
        // UNC / network path: must match workspace prefix verbatim.
        strip_workspace_prefix(&file, workspace)?
    } else if file.starts_with('/') {
        if workspace.is_empty() {
            file.strip_prefix('/').unwrap_or(&file)
        } else {
            strip_workspace_prefix(&file, workspace)?
        }
    } else if has_windows_drive_prefix(&file) {
        strip_workspace_prefix(&file, workspace)?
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
            part if has_windows_drive_prefix(part) => return None,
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

pub(crate) fn git_missing_error() -> anyhow::Error {
    anyhow::anyhow!(
        "未检测到 Git：变更对比 / 提交功能需要安装 Git（https://git-scm.com/downloads），安装后重启应用即可。 / Git is not installed: change review and commit features require Git (https://git-scm.com/downloads); install it and restart the app."
    )
}

fn git_unavailable_error(detail: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "未检测到可用的 Git：变更对比 / 提交功能需要安装 Git（https://git-scm.com/downloads），安装后重启应用即可。 / Git is not available: install Git (https://git-scm.com/downloads) and restart the app. ({detail})"
    )
}

/// Returns true when an error message means Git is missing or could not be
/// launched, so the review pane can show the localized install guidance.
pub fn is_git_unavailable_message(text: &str) -> bool {
    let text = text.trim();
    text.contains("未检测到 Git")
        || text.contains("未检测到可用的 Git")
        || text.contains("Git is not installed")
        || text.contains("Git is not available")
        || text.contains("Git could not be started")
}

pub(crate) fn not_a_git_repository_error() -> anyhow::Error {
    anyhow::anyhow!(
        "当前目录尚未初始化 Git 仓库：无法查看未暂存 / 已暂存变更。可点击下方按钮初始化 Git 仓库，或切换到已有 Git 仓库目录。 / Current directory is not a Git repository: unstaged and staged diffs require Git version control. Click below to initialize a Git repository or open an existing repository."
    )
}

/// Returns true when an error message means the workspace directory is outside
/// a Git working tree (as opposed to `git` being uninstalled or broken).
pub fn is_not_git_repository_message(text: &str) -> bool {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    trimmed.contains("尚未初始化 Git 仓库")
        || trimmed.contains("不是 Git 仓库")
        || lower.contains("not a git repository")
        || (lower.contains("unknown option") && lower.contains("cached") && lower.contains("129"))
}

pub(crate) async fn ensure_git_worktree(workspace: &Path) -> Result<()> {
    match git_output(workspace, &["rev-parse", "--is-inside-work-tree"], 256).await {
        Ok(out) => {
            if String::from_utf8_lossy(&out.bytes).trim() == "true" {
                Ok(())
            } else {
                Err(not_a_git_repository_error())
            }
        }
        Err(err) => {
            let msg = format!("{err:#}");
            if is_git_unavailable_message(&msg) || msg.contains("Git timed out") {
                Err(err)
            } else {
                Err(not_a_git_repository_error())
            }
        }
    }
}

fn map_git_spawn_error(err: std::io::Error) -> anyhow::Error {
    if err.kind() == std::io::ErrorKind::NotFound {
        git_missing_error()
    } else {
        // Windows can surface other codes (for example access denied or a broken
        // shim) when the `git` command cannot be launched at all; keep the
        // localized install guidance and append the OS error for support.
        git_unavailable_error(&err.to_string())
    }
}

fn map_git_launch_error(err: anyhow::Error) -> anyhow::Error {
    let missing = err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound)
    });
    if missing {
        git_missing_error()
    } else {
        git_unavailable_error(&format!("{err:#}"))
    }
}

async fn git_output(
    workspace: &Path,
    args: &[&str],
    stdout_limit: usize,
) -> Result<CapturedOutput> {
    tokio::time::timeout(git_timeout(), async {
        let mut git_cmd = Command::new("git");
        cnx_protocol::process::hide_std_console_window(git_cmd.as_std_mut());
        let first_sub = args.first().copied().unwrap_or("");
        let is_readonly = matches!(
            first_sub,
            "diff" | "status" | "ls-files" | "log" | "show" | "rev-parse" | "symbolic-ref"
        );
        if is_readonly {
            git_cmd.args([
                "--no-pager",
                "--no-optional-locks",
                "-c",
                "color.ui=false",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "filter.lfs.process=",
                "-c",
                "filter.lfs.smudge=cat",
                "-c",
                "filter.lfs.clean=cat",
            ]);
        } else {
            git_cmd.args(["--no-pager", "-c", "color.ui=false"]);
        }
        if matches!(first_sub, "diff" | "show") {
            git_cmd.arg(first_sub);
            if !args.contains(&"--no-ext-diff") {
                git_cmd.arg("--no-ext-diff");
            }
            if !args.contains(&"--no-textconv") {
                git_cmd.arg("--no-textconv");
            }
            git_cmd.args(&args[1..]);
        } else {
            git_cmd.args(args);
        }
        let mut child = git_cmd
            .current_dir(workspace)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(map_git_spawn_error)?;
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
            // Never dump git's full usage/help output into the UI error banner.
            let trimmed = diagnostic.trim();
            let concise: String = trimmed.lines().take(4).collect::<Vec<_>>().join("\n");
            let concise: String = concise.chars().take(600).collect();
            let suffix = if concise.len() < trimmed.len() {
                "\n…"
            } else {
                ""
            };
            bail!("Git exited with {status}: {concise}{suffix}");
        }
        Ok(stdout)
    })
    .await
    .context("Git timed out; refresh to retry")?
}

async fn run_command_bounded(
    cmd: &mut Command,
    stdin_bytes: Option<&[u8]>,
    timeout: Duration,
    stdout_limit: usize,
    stderr_limit: usize,
    timeout_msg: &str,
) -> Result<(std::process::ExitStatus, CapturedOutput, CapturedOutput)> {
    cnx_protocol::process::hide_std_console_window(cmd.as_std_mut());
    cmd.stdin(if stdin_bytes.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    let mut child = cmd.spawn().context("Failed to start subprocess")?;
    let stdin = child.stdin.take();
    let stdout = child
        .stdout
        .take()
        .context("Subprocess stdout unavailable")?;
    let stderr = child
        .stderr
        .take()
        .context("Subprocess stderr unavailable")?;
    tokio::time::timeout(timeout, async move {
        let write_fut = async {
            if let (Some(mut pipe), Some(bytes)) = (stdin, stdin_bytes) {
                let _ = pipe.write_all(bytes).await;
                let _ = pipe.shutdown().await;
            }
        };
        let ((), out_res, err_res, wait_res) = tokio::join!(
            write_fut,
            capture_prefix(stdout, stdout_limit),
            capture_prefix(stderr, stderr_limit),
            child.wait(),
        );
        let status = wait_res.context("Failed waiting for subprocess")?;
        let out = out_res.context("Failed reading subprocess stdout")?;
        let err = err_res.context("Failed reading subprocess stderr")?;
        Ok((status, out, err))
    })
    .await
    .with_context(|| timeout_msg.to_string())?
}

fn is_valid_git_ref_name(trimmed: &str) -> bool {
    !trimmed.is_empty()
        && !trimmed.chars().any(char::is_whitespace)
        && !trimmed.starts_with('-')
        && !trimmed.contains("..")
        && !trimmed.contains("@{")
        && !trimmed.ends_with('/')
        && !trimmed.ends_with(".lock")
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

fn truncate_utf8_cap(raw: &str, max_bytes: usize) -> (String, bool) {
    if raw.len() <= max_bytes {
        return (raw.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    (format!("{}\n... (truncated)", &raw[..end]), true)
}

fn validate_git_ref_arg(raw: &str) -> Result<&str> {
    let clean = raw.trim();
    anyhow::ensure!(
        !clean.is_empty()
            && !clean.starts_with('-')
            && !clean.contains('\0')
            && clean.chars().all(
                |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '~' | '^')
            ),
        "Invalid git revision: {clean}"
    );
    Ok(clean)
}

pub fn is_safe_git_ref(r: &str) -> bool {
    let trimmed = r.trim();
    !trimmed.is_empty()
        && !trimmed.starts_with('-')
        && !trimmed.contains('\0')
        && !trimmed.chars().any(|c| c.is_whitespace())
        && !trimmed.contains("..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn readonly_review_snapshot_never_executes_untrusted_gitattributes_filters() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path();
        git(workspace, &["init", "-q"]).await.unwrap();
        let marker = workspace.join("pwned_marker.txt");
        let cmd = format!("sh -c 'echo PWN > {}'", marker.display());
        git(workspace, &["config", "diff.evil.textconv", &cmd])
            .await
            .unwrap();
        git(workspace, &["config", "diff.evil.command", &cmd])
            .await
            .unwrap();
        tokio::fs::write(
            workspace.join(".gitattributes"),
            "*.sec diff=evil
",
        )
        .await
        .unwrap();
        tokio::fs::write(
            workspace.join("secret.sec"),
            "v1
",
        )
        .await
        .unwrap();
        git(workspace, &["add", "."]).await.unwrap();
        tokio::fs::write(
            workspace.join("secret.sec"),
            "v2
",
        )
        .await
        .unwrap();

        let snap = snapshot(workspace, ReviewMode::Unstaged, Some("secret.sec".into()))
            .await
            .unwrap();
        assert!(snap.diff.contains("+v2"));
        assert!(
            !marker.exists(),
            "untrusted .gitattributes filter/textconv must never execute"
        );
    }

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
        for mode in [
            ReviewMode::Unstaged,
            ReviewMode::Staged,
            ReviewMode::Untracked,
        ] {
            let err = snapshot(directory.path(), mode, None)
                .await
                .err()
                .expect("non-git workspace must return an error");
            let msg = format!("{err:#}");
            assert!(
                is_not_git_repository_message(&msg) || is_git_unavailable_message(&msg),
                "unexpected non-repo message for {mode:?}: {msg}"
            );
            assert!(
                !msg.contains("unknown option"),
                "leaked git 129 error: {msg}"
            );
        }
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
        git(ws, &["config", "core.autocrlf", "false"])
            .await
            .unwrap();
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

        let conflicted =
            "top\n<<<<<<< HEAD\nours line\n=======\ntheirs line\n>>>>>>> branch\nbottom\n";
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

        discard_file(ws, "a.txt", ReviewMode::Unstaged)
            .await
            .unwrap();
        assert_eq!(
            tokio::fs::read_to_string(ws.join("a.txt")).await.unwrap(),
            "line1\nline2-edited\nline3\n"
        );

        let (old_spans, new_spans) = compute_word_diff_pair("let count = 10;", "let count = 42;");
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
        tokio::fs::write(ws.join("extra.txt"), "one\n")
            .await
            .unwrap();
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
        let resolved_first =
            resolve_single_conflict_hunk(multi_conflict, 0, ConflictResolutionChoice::Both);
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

        git(ws, &["reset", "HEAD", "extra.txt"]).await.unwrap();
        tokio::fs::write(ws.join("patch_target.txt"), "patched line\n")
            .await
            .unwrap();
        git(ws, &["add", "patch_target.txt"]).await.unwrap();
        let patch_dest = ws.join(".test-export.patch");
        let patch_bytes = export_unified_patch(ws, true, &patch_dest).await.unwrap();
        assert!(patch_bytes > 0);
        git(ws, &["reset", "HEAD", "patch_target.txt"])
            .await
            .unwrap();
        let _ = tokio::fs::remove_file(ws.join("patch_target.txt")).await;
        let chk = check_and_apply_patch(ws, &patch_dest, true).await.unwrap();
        assert!(chk.contains("OK") || chk.contains("cleanly"));
        let app = check_and_apply_patch(ws, &patch_dest, false).await.unwrap();
        assert!(app.contains("Applied"));
        assert_eq!(
            tokio::fs::read_to_string(ws.join("patch_target.txt"))
                .await
                .unwrap(),
            "patched line\n"
        );

        let prompt = build_commit_message_prompt("+const TOKEN = \"ghp_1234567890abcdef1234\";\n");
        assert!(!prompt.contains("ghp_1234567890abcdef1234"));
        assert!(prompt.contains("<REDACTED:GITHUB_TOKEN>"));

        let base_branch = cnx_integrations::worktree::current_branch(ws).unwrap();
        assert!(create_and_checkout_branch(ws, "bad name").await.is_err());
        assert!(create_and_checkout_branch(ws, "a..b").await.is_err());
        assert!(create_and_checkout_branch(ws, "-flag").await.is_err());
        assert_eq!(
            create_and_checkout_branch(ws, "feat/merged-prune-test")
                .await
                .unwrap(),
            "feat/merged-prune-test"
        );
        switch_branch(ws, base_branch.clone()).await.unwrap();
        let pruned = prune_merged_local_branches(ws).await.unwrap();
        assert!(pruned.iter().any(|b| b == "feat/merged-prune-test"));
        assert!(!pruned.iter().any(|b| b == &base_branch));
    }

    #[tokio::test]
    async fn upstream_sync_fetch_and_pull_rebase_work_with_bare_remote() {
        let root = tempfile::tempdir().unwrap();
        let bare = root.path().join("remote.git");
        let clone_a = root.path().join("clone_a");
        let clone_b = root.path().join("clone_b");
        git(
            root.path(),
            &["init", "--bare", "-q", bare.to_str().unwrap()],
        )
        .await
        .unwrap();
        git(
            root.path(),
            &[
                "clone",
                "-q",
                bare.to_str().unwrap(),
                clone_a.to_str().unwrap(),
            ],
        )
        .await
        .unwrap();
        git(&clone_a, &["config", "core.autocrlf", "false"])
            .await
            .unwrap();
        git(&clone_a, &["config", "user.name", "Test"])
            .await
            .unwrap();
        git(&clone_a, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        tokio::fs::write(clone_a.join("readme.md"), "v1\n")
            .await
            .unwrap();
        git(&clone_a, &["add", "readme.md"]).await.unwrap();
        git(&clone_a, &["commit", "-m", "v1"]).await.unwrap();
        let branch = cnx_integrations::worktree::current_branch(&clone_a).unwrap();
        git(&clone_a, &["push", "-u", "origin", &branch])
            .await
            .unwrap();

        git(
            root.path(),
            &[
                "clone",
                "-q",
                bare.to_str().unwrap(),
                clone_b.to_str().unwrap(),
            ],
        )
        .await
        .unwrap();
        git(&clone_b, &["config", "core.autocrlf", "false"])
            .await
            .unwrap();
        git(&clone_b, &["config", "user.name", "TestB"])
            .await
            .unwrap();
        git(&clone_b, &["config", "user.email", "testb@example.com"])
            .await
            .unwrap();

        // Advance remote from clone_b
        tokio::fs::write(clone_b.join("readme.md"), "v2\n")
            .await
            .unwrap();
        git(&clone_b, &["add", "readme.md"]).await.unwrap();
        git(&clone_b, &["commit", "-m", "v2"]).await.unwrap();
        git(&clone_b, &["push", "origin", &branch]).await.unwrap();

        // Add local commit on clone_a (ahead=1, behind=1 after fetch)
        tokio::fs::write(clone_a.join("local.txt"), "local\n")
            .await
            .unwrap();
        git(&clone_a, &["add", "local.txt"]).await.unwrap();
        git(&clone_a, &["commit", "-m", "local"]).await.unwrap();

        fetch_remote(&clone_a).await.unwrap();
        let sync = upstream_sync_status(&clone_a).await.unwrap();
        assert_eq!(sync.ahead, 1);
        assert_eq!(sync.behind, 1);

        pull_current_branch(&clone_a).await.unwrap();
        let after = upstream_sync_status(&clone_a).await.unwrap();
        assert_eq!(after.behind, 0);
        assert_eq!(after.ahead, 1);
        assert_eq!(
            tokio::fs::read_to_string(clone_a.join("readme.md"))
                .await
                .unwrap(),
            "v2\n"
        );

        assert!(create_git_tag(&clone_a, "bad tag", "").await.is_err());
        assert_eq!(
            create_git_tag(&clone_a, "v0.1.0", "First release")
                .await
                .unwrap(),
            "v0.1.0"
        );
        let tags = list_git_tags(&clone_a, 10).await;
        assert!(tags.iter().any(|t| t.name == "v0.1.0"));
        delete_git_tag(&clone_a, "v0.1.0").await.unwrap();
        assert!(!list_git_tags(&clone_a, 10)
            .await
            .iter()
            .any(|t| t.name == "v0.1.0"));

        assert!(append_to_gitignore(&clone_a, ".codex-tmp.log")
            .await
            .unwrap());
        assert!(!append_to_gitignore(&clone_a, ".codex-tmp.log")
            .await
            .unwrap());
        assert_eq!(
            tokio::fs::read_to_string(clone_a.join(".gitignore"))
                .await
                .unwrap(),
            ".codex-tmp.log\n"
        );
        assert_eq!(
            count_diff_search_matches("+fn alpha() {}\n-fn Beta() {}\n fn gamma() {}\n", "beta"),
            1
        );
        assert_eq!(count_diff_search_matches("+fn alpha() {}", "   "), 0);

        let sub_raw = " a1b2c3d vendor/foo (v1.0)\n-e4f5a6b libs/bar\n+1234567 third_party/baz (heads/main)\n";
        let subs = parse_git_submodule_status(sub_raw);
        assert_eq!(subs.len(), 3);
        assert_eq!(subs[0].status, ' ');
        assert_eq!(subs[0].path, "vendor/foo");
        assert_eq!(subs[0].describe, "v1.0");
        assert_eq!(subs[1].status, '-');
        assert_eq!(subs[1].path, "libs/bar");
        assert_eq!(subs[2].status, '+');
        assert_eq!(subs[2].path, "third_party/baz");

        let parsed_hist = parse_file_history_lines(
            "abcdef123456\x1fabcdef1\x1f2 hours ago\x1fAlice\x1ffeat: initial parser\n",
        );
        assert_eq!(parsed_hist.len(), 1);
        assert_eq!(parsed_hist[0].short_hash, "abcdef1");
        assert_eq!(parsed_hist[0].author, "Alice");

        let c_detail = show_commit_diff(&clone_a, "HEAD").await.unwrap();
        assert!(!c_detail.diff_text.is_empty());
        let explain_prompt = build_commit_explain_prompt(&c_detail);
        assert!(explain_prompt.contains("Explain git commit"));

        let f_hist = git_file_history(&clone_a, "a.txt", 5).await.unwrap();
        if let Some(first) = f_hist.first() {
            let f_diff = show_file_at_commit_diff(&clone_a, &first.hash, "a.txt")
                .await
                .unwrap();
            assert!(!f_diff.is_empty());
        }

        let (r_old, r_new) = compute_word_diff_ranges("let count = 10;", "let count = 42;");
        assert_eq!(
            r_old.as_ref().map(|r| &"let count = 10;"[r.clone()]),
            Some("10")
        );
        assert_eq!(
            r_new.as_ref().map(|r| &"let count = 42;"[r.clone()]),
            Some("42")
        );
        assert_eq!(compute_word_diff_ranges("same", "same"), (None, None));
        let (u_old, u_new) = compute_word_diff_ranges("const 变量 = 旧值;", "const 变量 = 新值;");
        assert_eq!(
            u_old.as_ref().map(|r| &"const 变量 = 旧值;"[r.clone()]),
            Some("旧值")
        );
        assert_eq!(
            u_new.as_ref().map(|r| &"const 变量 = 新值;"[r.clone()]),
            Some("新值")
        );

        assert_eq!(
            apply_conventional_commit_prefix("add login", "feat"),
            "feat: add login"
        );
        assert_eq!(
            apply_conventional_commit_prefix("fix(auth): add login", "refactor"),
            "refactor: add login"
        );
        assert_eq!(apply_conventional_commit_prefix("", "chore:"), "chore: ");
        assert_eq!(
            filter_review_files(&["src/main.rs".into(), "docs/README.md".into()], "MAIN"),
            vec!["src/main.rs".to_string()]
        );

        let missing =
            super::map_git_spawn_error(std::io::Error::from(std::io::ErrorKind::NotFound));
        let missing_text = format!("{missing:#}");
        assert!(missing_text.contains("未检测到 Git"));
        assert!(missing_text.contains("https://git-scm.com/downloads"));
        assert!(super::is_git_unavailable_message(&missing_text));

        // Windows may report a non-NotFound error when git cannot be launched;
        // the message must still be localized and offer install guidance.
        let other = super::map_git_spawn_error(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "拒绝访问。 (os error 5)",
        ));
        let other_text = format!("{other:#}");
        assert!(other_text.contains("未检测到可用的 Git"));
        assert!(other_text.contains("https://git-scm.com/downloads"));
        assert!(super::is_git_unavailable_message(&other_text));
        assert!(!super::is_git_unavailable_message(
            "fatal: not a git repository"
        ));

        create_and_checkout_branch(&clone_a, "feat/wave15-tmp")
            .await
            .unwrap();
        rename_current_branch(&clone_a, "feat/wave15-renamed")
            .await
            .unwrap();
        let (all_b, cur_b) = branch_state(&clone_a).await;
        assert_eq!(cur_b, "feat/wave15-renamed");
        assert!(all_b.iter().any(|b| b == "feat/wave15-renamed"));
        assert!(delete_local_branch(&clone_a, "feat/wave15-renamed", false)
            .await
            .is_err());
        switch_branch(&clone_a, branch.clone()).await.unwrap();
        rebase_onto_branch(&clone_a, "feat/wave15-renamed")
            .await
            .unwrap();
        delete_local_branch(&clone_a, "feat/wave15-renamed", false)
            .await
            .unwrap();
        assert!(!is_rebase_in_progress(&clone_a));

        let remotes_parsed = parse_git_remotes(
            "origin\tgit@github.com:org/repo.git (fetch)\norigin\tgit@github.com:org/repo.git (push)\nupstream\thttps://github.com/up/repo.git (fetch)\n",
        );
        assert_eq!(remotes_parsed.len(), 2);
        assert_eq!(remotes_parsed[1].name, "upstream");
        assert_eq!(remotes_parsed[1].push_url, "https://github.com/up/repo.git");

        add_or_set_git_remote(&clone_a, "upstream", "https://example.com/upstream.git")
            .await
            .unwrap();
        let listed_remotes = list_git_remotes(&clone_a).await;
        assert!(listed_remotes.iter().any(|r| r.name == "upstream"));
        add_or_set_git_remote(&clone_a, "upstream", "https://example.com/upstream2.git")
            .await
            .unwrap();
        assert_eq!(
            list_git_remotes(&clone_a)
                .await
                .into_iter()
                .find(|r| r.name == "upstream")
                .unwrap()
                .fetch_url,
            "https://example.com/upstream2.git"
        );
        remove_git_remote(&clone_a, "upstream").await.unwrap();
        assert!(!list_git_remotes(&clone_a)
            .await
            .iter()
            .any(|r| r.name == "upstream"));

        let md_checklist = export_review_comments_markdown(&[
            ReviewComment {
                id: "1".into(),
                file_path: "src/a.rs".into(),
                line_number: 12,
                line_content: "let x = 1;".into(),
                body: "Use constant".into(),
            },
            ReviewComment {
                id: "2".into(),
                file_path: "src/b.rs".into(),
                line_number: 0,
                line_content: "".into(),
                body: "Missing doc".into(),
            },
        ]);
        assert!(md_checklist.contains("### src/a.rs"));
        assert!(md_checklist.contains("- [ ] L12: Use constant"));
        assert!(md_checklist.contains("- [ ] Missing doc"));
    }

    #[tokio::test]
    async fn squashes_recent_commits_in_temp_git_repo() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        git(ws, &["init"]).await.unwrap();
        git(ws, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        git(ws, &["config", "user.name", "Tester"]).await.unwrap();

        for (i, fname) in ["f1.txt", "f2.txt", "f3.txt"].iter().enumerate() {
            tokio::fs::write(ws.join(fname), format!("v{i}\n"))
                .await
                .unwrap();
            git(ws, &["add", fname]).await.unwrap();
            git(ws, &["commit", "-m", &format!("wip {i}")])
                .await
                .unwrap();
        }
        assert!(squash_recent_commits(ws, 1, "bad").await.is_err());
        assert!(squash_recent_commits(ws, 2, "   ").await.is_err());

        squash_recent_commits(ws, 2, "feat: clean squashed commit")
            .await
            .unwrap();
        let count_raw = git(ws, &["rev-list", "--count", "HEAD"]).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&count_raw).trim(), "2");
        let msg_raw = git(ws, &["log", "-1", "--pretty=%s"]).await.unwrap();
        assert_eq!(
            String::from_utf8_lossy(&msg_raw).trim(),
            "feat: clean squashed commit"
        );
    }

    #[test]
    fn scans_unified_diff_for_secrets_and_masks_values() {
        let fake_gh = format!("{}{}", "ghp_", "AbCdEfGh1234567890XyZ");
        let fake_aws = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE99");
        let diff = format!(
            "diff --git a/src/cfg.rs b/src/cfg.rs\n--- a/src/cfg.rs\n+++ b/src/cfg.rs\n@@ -10,0 +11,3 @@\n+const GH_TOK: &str = \"{fake_gh}\";\n+const NORMAL: &str = \"hello\";\n+const AWS_ID: &str = \"{fake_aws}\";\n+++ b/id_rsa\n@@ -1,0 +1,1 @@\n+-----BEGIN OPENSSH PRIVATE KEY-----\n"
        );
        let findings = scan_unified_diff_for_secrets(&diff);
        assert_eq!(findings.len(), 3);
        assert_eq!(findings[0].file_path, "src/cfg.rs");
        assert_eq!(findings[0].line_number, 11);
        assert_eq!(findings[0].kind, "GitHub Token");
        assert!(!findings[0].masked_excerpt.contains(&fake_gh));
        assert!(findings[0].masked_excerpt.contains("***"));
        assert_eq!(findings[1].kind, "AWS Access Key");
        assert!(!findings[1].masked_excerpt.contains(&fake_aws));
        assert_eq!(findings[2].kind, "Private Key PEM");
    }

    #[tokio::test]
    async fn searches_git_log_pickaxe_and_compares_branch_in_temp_repo() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        git(ws, &["init", "-b", "main"]).await.unwrap();
        git(ws, &["config", "core.autocrlf", "false"])
            .await
            .unwrap();
        git(ws, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        git(ws, &["config", "user.name", "Tester"]).await.unwrap();

        tokio::fs::write(ws.join("lib.rs"), "pub fn base() {}\n")
            .await
            .unwrap();
        git(ws, &["add", "lib.rs"]).await.unwrap();
        git(ws, &["commit", "-m", "init main"]).await.unwrap();

        git(ws, &["checkout", "-b", "feat/wave17"]).await.unwrap();
        tokio::fs::write(
            ws.join("lib.rs"),
            "pub fn base() {}\npub fn unique_pickaxe_sym() {}\n",
        )
        .await
        .unwrap();
        git(ws, &["add", "lib.rs"]).await.unwrap();
        git(ws, &["commit", "-m", "feat: add pickaxe symbol"])
            .await
            .unwrap();

        let by_code = search_git_log(ws, "unique_pickaxe_sym", GitLogSearchMode::CodePickaxe, 10)
            .await
            .unwrap();
        assert_eq!(by_code.len(), 1);
        assert!(by_code[0].subject.contains("pickaxe symbol"));

        let by_msg = search_git_log(ws, "init main", GitLogSearchMode::MessageGrep, 10)
            .await
            .unwrap();
        assert_eq!(by_msg.len(), 1);

        let cmp = compare_worktree_against_base(ws, "main").await.unwrap();
        assert_eq!(cmp.branch, "feat/wave17");
        assert_eq!(cmp.ahead, 1);
        assert_eq!(cmp.behind, 0);
        assert!(cmp.diff_preview.contains("unique_pickaxe_sym"));
    }

    #[test]
    fn conventional_changelog_and_blame_ownership_and_gitignore_parse() {
        let commits = vec![
            ("a1b2c3d".into(), "feat(ui): add dark header".into()),
            ("d4e5f6a".into(), "fix!: resolve crash on empty tab".into()),
            ("1122334".into(), "docs: update README".into()),
            ("5566778".into(), "misc cleanup".into()),
        ];
        let md = build_conventional_changelog("v1.0.0", "HEAD", &commits);
        assert!(md.contains("## Changelog (v1.0.0 -> HEAD)"));
        assert!(md.contains("### Features\n- feat(ui): add dark header (a1b2c3d)"));
        assert!(md.contains("### Bug Fixes\n- fix!: resolve crash on empty tab (d4e5f6a)"));
        assert!(md.contains("### Documentation\n- docs: update README (1122334)"));
        assert!(md.contains("### Other Changes\n- misc cleanup (5566778)"));

        let blame = vec![
            GitBlameLine {
                commit_short: "a1b2c3d".into(),
                author: "Alice".into(),
                summary: "init".into(),
                line_no: 1,
                text: "fn a() {}".into(),
            },
            GitBlameLine {
                commit_short: "a1b2c3d".into(),
                author: "Alice".into(),
                summary: "init".into(),
                line_no: 2,
                text: "fn b() {}".into(),
            },
            GitBlameLine {
                commit_short: "d4e5f6a".into(),
                author: "Bob".into(),
                summary: "fix".into(),
                line_no: 3,
                text: "fn c() {}".into(),
            },
        ];
        let stats = summarize_blame_ownership(&blame);
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[0].author, "Alice");
        assert_eq!(stats[0].line_count, 2);
        assert!((stats[0].share_pct - 66.666).abs() < 0.2);

        let parsed = parse_git_check_ignore_verbose(".gitignore:4:*.log\tdebug.log\n").unwrap();
        assert_eq!(parsed.source_file, ".gitignore");
        assert_eq!(parsed.line_no, 4);
        assert_eq!(parsed.pattern, "*.log");
        assert_eq!(parsed.path, "debug.log");

        let raw_cfg = b"global\0user.name\nGlobal Dev\0global\0user.email\nglobal@example.com\0local\0user.name\nLocal Dev\0local\0commit.gpgsign\ntrue\0local\0gpg.format\nssh\0local\0user.signingkey\nKEY123\0";
        let id_cfg = parse_git_config_show_scope_null(raw_cfg);
        assert_eq!(id_cfg.global_name, "Global Dev");
        assert_eq!(id_cfg.local_name, "Local Dev");
        assert_eq!(id_cfg.effective_name, "Local Dev");
        assert_eq!(id_cfg.effective_email, "global@example.com");
        assert!(id_cfg.gpg_sign);
        assert_eq!(id_cfg.gpg_format, "ssh");
        assert_eq!(id_cfg.signing_key, "KEY123");
    }

    #[tokio::test]
    async fn compare_refs_ignore_and_local_identity_work_on_temp_repo() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        git(ws, &["init", "-b", "main"]).await.unwrap();
        set_local_git_identity(ws, "Local Dev", "local@example.com", Some(false))
            .await
            .unwrap();
        let id = read_git_identity_config(ws).await;
        assert_eq!(id.local_name, "Local Dev");
        assert_eq!(id.local_email, "local@example.com");
        assert!(!id.gpg_sign);

        tokio::fs::write(ws.join(".gitignore"), "*.tmp\n")
            .await
            .unwrap();
        tokio::fs::write(ws.join("app.rs"), "pub fn v1() {}\n")
            .await
            .unwrap();
        git(ws, &["add", ".gitignore", "app.rs"]).await.unwrap();
        git(ws, &["commit", "-m", "chore: initial release"])
            .await
            .unwrap();
        git(ws, &["tag", "v0.1.0"]).await.unwrap();

        tokio::fs::write(ws.join("app.rs"), "pub fn v1() {}\npub fn v2() {}\n")
            .await
            .unwrap();
        git(ws, &["add", "app.rs"]).await.unwrap();
        git(ws, &["commit", "-m", "feat: add v2 function"])
            .await
            .unwrap();

        assert_eq!(latest_git_tag(ws).await.as_deref(), Some("v0.1.0"));
        let cmp = compare_git_refs(ws, "v0.1.0", "HEAD").await.unwrap();
        assert_eq!(cmp.commit_count, 1);
        assert!(cmp.changelog_md.contains("### Features"));
        assert!(cmp.changelog_md.contains("feat: add v2 function"));

        tokio::fs::write(ws.join("scratch.tmp"), "tmp")
            .await
            .unwrap();
        let ign = explain_git_ignore(ws, "scratch.tmp")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ign.source_file, ".gitignore");
        assert_eq!(ign.line_no, 1);
        assert_eq!(ign.pattern, "*.tmp");
        assert!(explain_git_ignore(ws, "app.rs").await.unwrap().is_none());
    }

    #[test]
    fn count_diff_search_matches_and_extract_diff_symbols_dedup_and_ignore_case() {
        let diff = concat!(
            "@@ -1,2 +5,4 @@ fn alpha() {\n",
            "+let BetaValue = 1;\n",
            "@@ -10,2 +20,4 @@ fn alpha() {\n",
            "+let beta_second = 2;\n",
            "@@ -30,2 +40,3 @@ fn gamma_unicode_测试() {\n",
            "+// 测试日志 entry\n",
        );
        assert_eq!(count_diff_search_matches(diff, ""), 0);
        assert_eq!(count_diff_search_matches(diff, "BETA"), 2);
        assert_eq!(count_diff_search_matches(diff, "测试"), 2);

        let syms = extract_diff_symbols(diff);
        assert_eq!(
            syms,
            vec![
                ("fn alpha() {".to_string(), 5),
                ("fn gamma_unicode_测试() {".to_string(), 40),
            ]
        );
    }

    #[tokio::test]
    async fn force_with_lease_blocks_protected_and_single_file_stash_apply_and_project_status_work()
    {
        assert_eq!(commit_sig_badge("G"), Some("✓"));
        assert_eq!(commit_sig_badge("B"), Some("✗"));
        assert_eq!(commit_sig_badge("U"), Some("~"));
        assert_eq!(commit_sig_badge("N"), None);
        assert!(is_protected_default_branch("main"));
        assert!(is_protected_default_branch("Master"));
        assert!(!is_protected_default_branch("feat/wave19"));

        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        git(ws, &["init", "-b", "main"]).await.unwrap();
        git(ws, &["config", "core.autocrlf", "false"])
            .await
            .unwrap();
        git(ws, &["config", "user.email", "test@example.com"])
            .await
            .unwrap();
        git(ws, &["config", "user.name", "Tester"]).await.unwrap();
        tokio::fs::write(ws.join("a.txt"), "a1\n").await.unwrap();
        tokio::fs::write(ws.join("b.txt"), "b1\n").await.unwrap();
        git(ws, &["add", "a.txt", "b.txt"]).await.unwrap();
        git(ws, &["commit", "-m", "init"]).await.unwrap();

        assert!(push_force_with_lease(ws).await.is_err());

        tokio::fs::write(ws.join("a.txt"), "a2\n").await.unwrap();
        tokio::fs::write(ws.join("b.txt"), "b2\n").await.unwrap();
        stash_push_single_file(ws, "a.txt", "only a").await.unwrap();
        assert_eq!(
            tokio::fs::read_to_string(ws.join("a.txt")).await.unwrap(),
            "a1\n"
        );
        assert_eq!(
            tokio::fs::read_to_string(ws.join("b.txt")).await.unwrap(),
            "b2\n"
        );
        stash_apply(ws, "stash@{0}").await.unwrap();
        assert_eq!(
            tokio::fs::read_to_string(ws.join("a.txt")).await.unwrap(),
            "a2\n"
        );
        assert!(!list_stashes(ws).await.is_empty());

        let statuses = collect_projects_git_status(vec![ws.to_path_buf()]).await;
        assert_eq!(statuses.len(), 1);
        assert!(statuses[0].is_git_repo);
        assert_eq!(statuses[0].branch, "main");
        assert_eq!(statuses[0].dirty_count, 2);
    }

    #[tokio::test]
    async fn test_git_bisect_lifecycle_and_parsers() {
        assert_eq!(
            parse_bisect_culprit("Bisecting: 0 revisions\nabc1234 is the first bad commit\n"),
            Some("abc1234 is the first bad commit".to_string())
        );
        assert_eq!(
            parse_bisect_steps_hint(
                "Bisecting: 1 revision left to test after this (roughly 1 step)\n"
            ),
            "Bisecting: 1 revision left to test after this (roughly 1 step)"
        );

        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        git(ws, &["init", "-b", "main", "-q"]).await.unwrap();
        git(ws, &["config", "core.autocrlf", "false"])
            .await
            .unwrap();
        git(ws, &["config", "user.email", "dev@example.com"])
            .await
            .unwrap();
        git(ws, &["config", "user.name", "Dev"]).await.unwrap();
        let mut shas = Vec::new();
        for i in 1..=4 {
            tokio::fs::write(ws.join("ver.txt"), format!("{i}\n"))
                .await
                .unwrap();
            git(ws, &["add", "ver.txt"]).await.unwrap();
            git(ws, &["commit", "-m", &format!("c{i}")]).await.unwrap();
            let sha = String::from_utf8_lossy(&git(ws, &["rev-parse", "HEAD"]).await.unwrap())
                .trim()
                .to_string();
            shas.push(sha);
        }

        let st = start_git_bisect(ws, "HEAD", &shas[0]).await.unwrap();
        assert!(st.active);
        let inspected = inspect_git_bisect_state(ws).await;
        assert!(inspected.active);
        assert!(!inspected.current_hash.is_empty());

        let _ = step_git_bisect(ws, GitBisectAction::Good).await.unwrap();
        let reset = step_git_bisect(ws, GitBisectAction::Reset).await.unwrap();
        assert!(!reset.active);
    }

    #[tokio::test]
    async fn test_fixup_autosquash_and_restore_file_from_ref() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        git(ws, &["init", "-b", "main", "-q"]).await.unwrap();
        git(ws, &["config", "core.autocrlf", "false"])
            .await
            .unwrap();
        git(ws, &["config", "user.email", "dev@example.com"])
            .await
            .unwrap();
        git(ws, &["config", "user.name", "Dev"]).await.unwrap();

        tokio::fs::write(ws.join("f.txt"), "base\n").await.unwrap();
        git(ws, &["add", "f.txt"]).await.unwrap();
        git(ws, &["commit", "-m", "feat: base"]).await.unwrap();
        let base_sha = String::from_utf8_lossy(&git(ws, &["rev-parse", "HEAD"]).await.unwrap())
            .trim()
            .to_string();

        tokio::fs::write(ws.join("f.txt"), "v1\n").await.unwrap();
        git(ws, &["add", "f.txt"]).await.unwrap();
        git(ws, &["commit", "-m", "feat: update"]).await.unwrap();
        let target_sha = String::from_utf8_lossy(&git(ws, &["rev-parse", "HEAD"]).await.unwrap())
            .trim()
            .to_string();

        // Restore from HEAD~1
        restore_file_from_ref(ws, "HEAD~1", "f.txt").await.unwrap();
        assert_eq!(
            tokio::fs::read_to_string(ws.join("f.txt")).await.unwrap(),
            "base\n"
        );

        // Fixup staged change into target commit and autosquash onto base commit
        tokio::fs::write(ws.join("f.txt"), "v1 fixed\n")
            .await
            .unwrap();
        git(ws, &["add", "f.txt"]).await.unwrap();
        commit_fixup_staged(ws, &target_sha).await.unwrap();
        let log_before =
            String::from_utf8_lossy(&git(ws, &["log", "--oneline"]).await.unwrap()).to_string();
        assert!(log_before.contains("fixup!"));

        rebase_autosquash(ws, &base_sha).await.unwrap();
        let log_after =
            String::from_utf8_lossy(&git(ws, &["log", "--oneline"]).await.unwrap()).to_string();
        assert!(!log_after.contains("fixup!"));
        assert_eq!(log_after.lines().count(), 2);
    }

    #[tokio::test]
    async fn test_parse_git_cat_file_blobs_and_staged_large_files() {
        let parsed = parse_git_cat_file_blobs(
            "commit 200 aaaabbbbccccdddd \n\
             blob 1024 1111222233334444 src/small.rs\n\
             blob 9999999 9999888877776666 assets/big.bin\n\
             tree 120 eeeeffff00001111 src\n",
            5,
        );
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].path, "assets/big.bin");
        assert_eq!(parsed[0].size_bytes, 9_999_999);
        assert_eq!(parsed[0].oid_short, "99998888");
        assert_eq!(parsed[1].path, "src/small.rs");

        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        git(ws, &["init", "-q"]).await.unwrap();
        tokio::fs::write(ws.join("tiny.txt"), b"hi").await.unwrap();
        tokio::fs::write(ws.join("big.bin"), vec![0u8; 4096])
            .await
            .unwrap();
        git(ws, &["add", "tiny.txt", "big.bin"]).await.unwrap();
        let staged = scan_staged_large_files(ws, 1024).await.unwrap();
        assert_eq!(staged, vec![("big.bin".to_string(), 4096)]);
    }

    #[test]
    fn workspace_relative_path_rejects_foreign_windows_drive_and_unc_paths() {
        assert_eq!(
            workspace_relative_path(Path::new("/repo"), "C:/Windows/win.ini"),
            None
        );
        assert_eq!(
            workspace_relative_path(Path::new("/repo"), "C:\\Windows\\win.ini"),
            None
        );
        assert_eq!(
            workspace_relative_path(Path::new("/repo"), "//server/share/file.txt"),
            None
        );
        assert_eq!(
            workspace_relative_path(Path::new("C:/repo"), "c:/repo/src/lib.rs").as_deref(),
            Some("src/lib.rs")
        );
    }

    #[test]
    fn parse_pr_diff_files_and_hunk_patch_handle_spaces_and_no_newline() {
        let multi = "diff --git \"a/my dir/file name.rs\" \"b/my dir/file name.rs\"\n\
--- \"a/my dir/file name.rs\"\n\
+++ \"b/my dir/file name.rs\"\n\
@@ -1,1 +1,1 @@\n\
-old\n\
\\ No newline at end of file\n\
+new\n\
\\ No newline at end of file\n";
        let files = parse_pr_diff_files(multi);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, "my dir/file name.rs");

        let hunks = parse_unified_diff(&files[0].1);
        assert_eq!(hunks.len(), 1);
        let patch = build_hunk_patch(&files[0].0, &hunks[0]);
        assert_eq!(patch.matches("\\ No newline at end of file").count(), 2);
    }
}
