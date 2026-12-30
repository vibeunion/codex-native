use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GitLogSearchMode {
    #[default]
    MessageGrep,
    CodePickaxe,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitLogSearchHit {
    pub hash: String,
    pub short_hash: String,
    pub date_rel: String,
    pub author: String,
    pub subject: String,
}

pub fn parse_git_log_search_lines(raw: &str) -> Vec<GitLogSearchHit> {
    raw.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let parts: Vec<&str> = trimmed.split('\x1f').collect();
            if parts.len() < 5 {
                return None;
            }
            Some(GitLogSearchHit {
                hash: parts[0].trim().to_string(),
                short_hash: parts[1].trim().to_string(),
                date_rel: parts[2].trim().to_string(),
                author: parts[3].trim().to_string(),
                subject: parts[4..].join(" ").trim().to_string(),
            })
        })
        .collect()
}

pub async fn search_git_log(
    workspace: &Path,
    query: &str,
    mode: GitLogSearchMode,
    limit: usize,
) -> Result<Vec<GitLogSearchHit>> {
    let clean = query.trim();
    anyhow::ensure!(!clean.is_empty(), "Search query cannot be empty");
    let lim = limit.clamp(1, 50).to_string();
    let raw = match mode {
        GitLogSearchMode::MessageGrep => {
            let grep_arg = format!("--grep={clean}");
            git(
                workspace,
                &[
                    "log",
                    "-n",
                    &lim,
                    "-i",
                    &grep_arg,
                    "--pretty=format:%H%x1f%h%x1f%ar%x1f%an%x1f%s",
                ],
            )
            .await?
        }
        GitLogSearchMode::CodePickaxe => {
            git(
                workspace,
                &[
                    "log",
                    "-n",
                    &lim,
                    "-S",
                    clean,
                    "--pretty=format:%H%x1f%h%x1f%ar%x1f%an%x1f%s",
                ],
            )
            .await?
        }
    };
    Ok(parse_git_log_search_lines(&String::from_utf8_lossy(&raw)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeCompareReport {
    pub worktree_path: String,
    pub branch: String,
    pub base_ref: String,
    pub dirty_count: usize,
    pub ahead: usize,
    pub behind: usize,
    pub stat_summary: String,
    pub diff_preview: String,
}

pub async fn compare_worktree_against_base(
    worktree_path: &Path,
    base_ref: &str,
) -> Result<WorktreeCompareReport> {
    let clean_base = if base_ref.trim().is_empty() {
        "main"
    } else {
        base_ref.trim()
    };
    let branch_raw = git(worktree_path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .unwrap_or_default();
    let branch = String::from_utf8_lossy(&branch_raw).trim().to_string();
    let status_raw = git(worktree_path, &["status", "--porcelain"])
        .await
        .unwrap_or_default();
    let dirty_count = String::from_utf8_lossy(&status_raw)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count();

    let range = format!("{clean_base}...HEAD");
    let (ahead, behind) = match git(
        worktree_path,
        &["rev-list", "--left-right", "--count", &range],
    )
    .await
    {
        Ok(counts_raw) => {
            let text = String::from_utf8_lossy(&counts_raw);
            let mut parts = text.split_whitespace();
            let b = parts
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let a = parts
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            (a, b)
        }
        Err(_) => (0, 0),
    };

    let stat_summary = git(worktree_path, &["diff", "--stat", &range])
        .await
        .map(|b| String::from_utf8_lossy(&b).trim().to_string())
        .unwrap_or_default();
    let raw_diff = git(worktree_path, &["diff", &range])
        .await
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let mut end = raw_diff.len().min(12 * 1024);
    while end > 0 && !raw_diff.is_char_boundary(end) {
        end -= 1;
    }
    let mut diff_preview = raw_diff[..end].to_string();
    if raw_diff.len() > end {
        diff_preview.push_str("\n... (truncated)");
    }

    Ok(WorktreeCompareReport {
        worktree_path: worktree_path.display().to_string(),
        branch,
        base_ref: clean_base.to_string(),
        dirty_count,
        ahead,
        behind,
        stat_summary,
        diff_preview,
    })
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

fn count_file_lines_up_to(path: &Path, cap: usize) -> Option<usize> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; 8192];
    let mut newlines = 0usize;
    let mut total_bytes = 0usize;
    let mut last_byte = b'\n';
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total_bytes += n;
                last_byte = buf[n - 1];
                newlines += buf[..n].iter().filter(|&&b| b == b'\n').count();
                if newlines >= cap {
                    return Some(cap);
                }
            }
            Err(_) => return None,
        }
    }
    if total_bytes == 0 {
        Some(0)
    } else if last_byte != b'\n' {
        Some((newlines + 1).min(cap))
    } else {
        Some(newlines.min(cap))
    }
}

pub async fn git_blame_file(
    workspace: &Path,
    rel_path: &str,
    max_lines: usize,
) -> Result<Vec<GitBlameLine>> {
    if max_lines == 0 {
        return Ok(Vec::new());
    }
    let safe_rel =
        workspace_relative_path(workspace, rel_path).context("Invalid workspace file path")?;
    let full_path = workspace.join(&safe_rel);
    let line_cap = count_file_lines_up_to(&full_path, max_lines);
    if line_cap == Some(0) {
        return Ok(Vec::new());
    }
    let bytes = if let Some(end_line) = line_cap {
        let range = format!("1,{end_line}");
        match git(
            workspace,
            &["blame", "--line-porcelain", "-L", &range, "--", &safe_rel],
        )
        .await
        {
            Ok(out) => out,
            Err(err) if err.to_string().contains("has only") => {
                git(workspace, &["blame", "--line-porcelain", "--", &safe_rel]).await?
            }
            Err(err) => return Err(err),
        }
    } else {
        git(workspace, &["blame", "--line-porcelain", "--", &safe_rel]).await?
    };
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

pub async fn git_reset_to_ref(workspace: &Path, target_ref: &str, soft: bool) -> Result<String> {
    let mode = if soft { "--soft" } else { "--mixed" };
    let clean = target_ref.trim();
    anyhow::ensure!(is_safe_git_ref(clean), "Invalid git ref target");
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDiffDetail {
    pub hash: String,
    pub short_hash: String,
    pub header: String,
    pub diff_text: String,
    pub truncated: bool,
}

pub async fn show_commit_diff(workspace: &Path, hash: &str) -> Result<CommitDiffDetail> {
    let clean = validate_git_ref_arg(hash)?;
    let raw_bytes = git(
        workspace,
        &["show", "--stat", "--patch", "--no-color", clean],
    )
    .await?;
    let full = String::from_utf8_lossy(&raw_bytes);
    let header = full
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(clean)
        .trim()
        .to_string();
    let short_hash = clean.chars().take(8).collect();
    let (diff_text, truncated) = truncate_utf8_cap(&full, 96_000);
    Ok(CommitDiffDetail {
        hash: clean.to_string(),
        short_hash,
        header,
        diff_text,
        truncated,
    })
}

pub fn build_commit_explain_prompt(detail: &CommitDiffDetail) -> String {
    let (excerpt, _) = truncate_utf8_cap(&detail.diff_text, 12_000);
    format!(
        "Explain git commit `{}` ({}):\n\
         1. Summarize the core intent and architectural impact.\n\
         2. Identify edge cases, potential regressions, or missing tests.\n\n\
         ```diff\n{excerpt}\n```",
        detail.short_hash, detail.header
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitFileHistoryEntry {
    pub hash: String,
    pub short_hash: String,
    pub relative_time: String,
    pub author: String,
    pub subject: String,
}

pub fn parse_file_history_lines(raw: &str) -> Vec<GitFileHistoryEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut segs = line.splitn(5, '\x1f');
        let Some(hash) = segs.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let short_hash = segs
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| hash.chars().take(8).collect());
        out.push(GitFileHistoryEntry {
            hash: hash.to_string(),
            short_hash,
            relative_time: segs.next().unwrap_or("").trim().to_string(),
            author: segs.next().unwrap_or("").trim().to_string(),
            subject: segs.next().unwrap_or("").trim().to_string(),
        });
    }
    out
}

pub async fn git_file_history(
    workspace: &Path,
    rel_path: &str,
    limit: usize,
) -> Result<Vec<GitFileHistoryEntry>> {
    let clean_path = rel_path.trim();
    anyhow::ensure!(
        !clean_path.is_empty() && !clean_path.starts_with('-'),
        "Invalid relative file path"
    );
    let count_arg = format!("-n{}", limit.clamp(1, 50));
    let bytes = git(
        workspace,
        &[
            "log",
            "--follow",
            &count_arg,
            "--format=%H%x1f%h%x1f%cr%x1f%an%x1f%s",
            "--",
            clean_path,
        ],
    )
    .await?;
    Ok(parse_file_history_lines(&String::from_utf8_lossy(&bytes)))
}

pub async fn show_file_at_commit_diff(
    workspace: &Path,
    hash: &str,
    rel_path: &str,
) -> Result<String> {
    let clean_hash = validate_git_ref_arg(hash)?;
    let clean_path = rel_path.trim();
    anyhow::ensure!(
        !clean_path.is_empty() && !clean_path.starts_with('-'),
        "Invalid relative file path"
    );
    let bytes = git(
        workspace,
        &["show", "--no-color", clean_hash, "--", clean_path],
    )
    .await?;
    let (text, _) = truncate_utf8_cap(&String::from_utf8_lossy(&bytes), 64_000);
    Ok(text)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefCompareReport {
    pub base_ref: String,
    pub head_ref: String,
    pub commit_count: usize,
    pub commits: Vec<(String, String)>,
    pub shortstat: String,
    pub diff_stat: String,
    pub changelog_md: String,
}

fn conventional_commit_kind(subject: &str) -> &'static str {
    let trimmed = subject.trim();
    if let Some((prefix, _)) = trimmed.split_once(':') {
        let base = prefix
            .split('(')
            .next()
            .unwrap_or(prefix)
            .trim_end_matches('!')
            .trim()
            .to_ascii_lowercase();
        return match base.as_str() {
            "feat" | "feature" => "feat",
            "fix" | "bugfix" | "hotfix" => "fix",
            "refactor" | "perf" => "refactor",
            "docs" | "doc" => "docs",
            _ => "other",
        };
    }
    "other"
}

pub fn build_conventional_changelog(
    base_ref: &str,
    head_ref: &str,
    commits: &[(String, String)],
) -> String {
    let mut feats = Vec::new();
    let mut fixes = Vec::new();
    let mut refactors = Vec::new();
    let mut docs = Vec::new();
    let mut others = Vec::new();
    for (hash, subject) in commits {
        let line = format!("- {} ({})", subject.trim(), hash.trim());
        match conventional_commit_kind(subject) {
            "feat" => feats.push(line),
            "fix" => fixes.push(line),
            "refactor" => refactors.push(line),
            "docs" => docs.push(line),
            _ => others.push(line),
        }
    }
    let mut sections = vec![format!(
        "## Changelog ({} -> {})",
        base_ref.trim(),
        head_ref.trim()
    )];
    for (title, items) in [
        ("### Features", feats),
        ("### Bug Fixes", fixes),
        ("### Refactoring & Performance", refactors),
        ("### Documentation", docs),
        ("### Other Changes", others),
    ] {
        if !items.is_empty() {
            sections.push(format!("{title}\n{}", items.join("\n")));
        }
    }
    sections.join("\n\n")
}

pub async fn latest_git_tag(workspace: &Path) -> Option<String> {
    let out = git(workspace, &["describe", "--tags", "--abbrev=0"])
        .await
        .ok()?;
    let tag = String::from_utf8_lossy(&out).trim().to_string();
    if tag.is_empty() {
        None
    } else {
        Some(tag)
    }
}

pub async fn compare_git_refs(
    workspace: &Path,
    base_ref: &str,
    head_ref: &str,
) -> Result<RefCompareReport> {
    let base = base_ref.trim();
    let head = if head_ref.trim().is_empty() {
        "HEAD"
    } else {
        head_ref.trim()
    };
    anyhow::ensure!(is_safe_git_ref(base), "Invalid base git ref");
    anyhow::ensure!(is_safe_git_ref(head), "Invalid head git ref");
    let range_log = format!("{base}..{head}");
    let range_diff = format!("{base}...{head}");
    let log_bytes = git(
        workspace,
        &[
            "log",
            "--no-merges",
            "-n",
            "150",
            "--pretty=format:%h%x09%s",
            &range_log,
        ],
    )
    .await?;
    let commits: Vec<(String, String)> = String::from_utf8_lossy(&log_bytes)
        .lines()
        .filter_map(|line| {
            let (h, s) = line.split_once('\t')?;
            let hs = h.trim();
            let ss = s.trim();
            if hs.is_empty() || ss.is_empty() {
                None
            } else {
                Some((hs.to_string(), ss.to_string()))
            }
        })
        .collect();
    let shortstat_bytes = git(workspace, &["diff", "--shortstat", &range_diff])
        .await
        .unwrap_or_default();
    let stat_bytes = git(workspace, &["diff", "--stat", &range_diff])
        .await
        .unwrap_or_default();
    let changelog_md = build_conventional_changelog(base, head, &commits);
    let (diff_stat, _) = truncate_utf8_cap(&String::from_utf8_lossy(&stat_bytes), 16_000);
    Ok(RefCompareReport {
        base_ref: base.to_string(),
        head_ref: head.to_string(),
        commit_count: commits.len(),
        commits,
        shortstat: String::from_utf8_lossy(&shortstat_bytes).trim().to_string(),
        diff_stat,
        changelog_md,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlameAuthorStat {
    pub author: String,
    pub line_count: usize,
    pub share_pct: f32,
}

pub fn summarize_blame_ownership(lines: &[GitBlameLine]) -> Vec<BlameAuthorStat> {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut total = 0usize;
    for bl in lines {
        let author = bl.author.trim();
        if author.is_empty() {
            continue;
        }
        *counts.entry(author.to_string()).or_insert(0) += 1;
        total += 1;
    }
    if total == 0 {
        return Vec::new();
    }
    let mut list: Vec<BlameAuthorStat> = counts
        .into_iter()
        .map(|(author, line_count)| BlameAuthorStat {
            author,
            line_count,
            share_pct: (line_count as f32 * 100.0) / total as f32,
        })
        .collect();
    list.sort_by(|a, b| {
        b.line_count
            .cmp(&a.line_count)
            .then_with(|| a.author.cmp(&b.author))
    });
    list.truncate(5);
    list
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitBisectAction {
    Good,
    Bad,
    Skip,
    Reset,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitBisectState {
    pub active: bool,
    pub current_hash: String,
    pub current_subject: String,
    pub steps_hint: String,
    pub log_tail: Vec<String>,
    pub culprit_commit: Option<String>,
}

pub fn parse_bisect_culprit(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .find(|line| line.contains("is the first bad commit"))
        .map(ToString::to_string)
}

pub fn parse_bisect_steps_hint(output: &str) -> String {
    output
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("Bisecting:"))
        .unwrap_or("")
        .to_string()
}

pub async fn inspect_git_bisect_state(workspace: &Path) -> GitBisectState {
    let Ok(path_bytes) = git(workspace, &["rev-parse", "--git-path", "BISECT_START"]).await else {
        return GitBisectState::default();
    };
    let rel_bisect = String::from_utf8_lossy(&path_bytes).trim().to_string();
    let bisect_path = if Path::new(&rel_bisect).is_absolute() {
        std::path::PathBuf::from(&rel_bisect)
    } else {
        workspace.join(&rel_bisect)
    };
    if !bisect_path.exists() {
        return GitBisectState::default();
    }
    let current_hash = git(workspace, &["rev-parse", "--short", "HEAD"])
        .await
        .map(|b| String::from_utf8_lossy(&b).trim().to_string())
        .unwrap_or_default();
    let current_subject = git(workspace, &["log", "-1", "--format=%s"])
        .await
        .map(|b| String::from_utf8_lossy(&b).trim().to_string())
        .unwrap_or_default();
    let log_tail = git(workspace, &["bisect", "log"])
        .await
        .map(|b| {
            let lines: Vec<String> = String::from_utf8_lossy(&b)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(ToString::to_string)
                .collect();
            let start = lines.len().saturating_sub(10);
            lines[start..].to_vec()
        })
        .unwrap_or_default();
    GitBisectState {
        active: true,
        current_hash,
        current_subject,
        steps_hint: String::new(),
        log_tail,
        culprit_commit: None,
    }
}

async fn run_git_bisect_cmd_raw(
    workspace: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<String> {
    let mut cmd = Command::new("git");
    cnx_protocol::process::hide_tokio_console_window(&mut cmd);
    cmd.args(["--no-pager", "-c", "color.ui=false"])
        .args(args)
        .current_dir(workspace)
        .env("GIT_OPTIONAL_LOCKS", "0");
    let (status, stdout, stderr) = run_command_bounded(
        &mut cmd,
        None,
        timeout,
        256 * 1024,
        GIT_STDERR_LIMIT,
        "git bisect timed out",
    )
    .await
    .context("Failed to execute git bisect")?;
    let mut combined = String::from_utf8_lossy(&stdout.bytes).to_string();
    let err = String::from_utf8_lossy(&stderr.bytes);
    if !err.trim().is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&err);
    }
    if !status.success() {
        bail!("git {} failed: {}", args.join(" "), combined.trim());
    }
    Ok(combined)
}

pub async fn start_git_bisect(
    workspace: &Path,
    bad_ref: &str,
    good_ref: &str,
) -> Result<GitBisectState> {
    let bad = bad_ref.trim();
    let good = good_ref.trim();
    anyhow::ensure!(is_safe_git_ref(bad), "Invalid bad git ref");
    anyhow::ensure!(is_safe_git_ref(good), "Invalid good git ref");
    let combined =
        run_git_bisect_cmd_raw(workspace, &["bisect", "start", bad, good], git_timeout()).await?;
    let mut st = inspect_git_bisect_state(workspace).await;
    st.steps_hint = parse_bisect_steps_hint(&combined);
    st.culprit_commit = parse_bisect_culprit(&combined);
    Ok(st)
}

pub async fn step_git_bisect(workspace: &Path, action: GitBisectAction) -> Result<GitBisectState> {
    let verb = match action {
        GitBisectAction::Good => "good",
        GitBisectAction::Bad => "bad",
        GitBisectAction::Skip => "skip",
        GitBisectAction::Reset => "reset",
    };
    let combined = run_git_bisect_cmd_raw(workspace, &["bisect", verb], git_timeout()).await?;
    let mut st = inspect_git_bisect_state(workspace).await;
    if !matches!(action, GitBisectAction::Reset) {
        st.steps_hint = parse_bisect_steps_hint(&combined);
        st.culprit_commit = parse_bisect_culprit(&combined);
        if st.culprit_commit.is_some() && st.steps_hint.is_empty() {
            st.steps_hint = combined.lines().next().unwrap_or("").trim().to_string();
        }
    }
    Ok(st)
}

pub async fn run_git_bisect_command(
    workspace: &Path,
    bad_ref: &str,
    good_ref: &str,
    test_cmd: &str,
) -> Result<GitBisectState> {
    let bad = bad_ref.trim();
    let good = good_ref.trim();
    let cmd = test_cmd.trim();
    anyhow::ensure!(is_safe_git_ref(bad), "Invalid bad git ref");
    anyhow::ensure!(is_safe_git_ref(good), "Invalid good git ref");
    anyhow::ensure!(!cmd.is_empty(), "Bisect test command must not be empty");
    run_git_bisect_cmd_raw(workspace, &["bisect", "start", bad, good], git_timeout()).await?;
    #[cfg(windows)]
    let run_res = tokio::time::timeout(
        Duration::from_secs(120),
        run_git_bisect_cmd_raw(
            workspace,
            &["bisect", "run", "cmd", "/C", cmd],
            Duration::from_secs(120),
        ),
    )
    .await;
    #[cfg(not(windows))]
    let run_res = tokio::time::timeout(
        Duration::from_secs(120),
        run_git_bisect_cmd_raw(
            workspace,
            &["bisect", "run", "sh", "-c", cmd],
            Duration::from_secs(120),
        ),
    )
    .await;
    let combined = match run_res {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => {
            let _ = run_git_bisect_cmd_raw(workspace, &["bisect", "reset"], git_timeout()).await;
            return Err(e);
        }
        Err(_) => {
            let _ = run_git_bisect_cmd_raw(workspace, &["bisect", "reset"], git_timeout()).await;
            bail!("git bisect run timed out after 120s (bisect reset completed)");
        }
    };
    let culprit = parse_bisect_culprit(&combined);
    let hint = parse_bisect_steps_hint(&combined);
    let mut tail: Vec<String> = combined
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect();
    if tail.len() > 12 {
        tail = tail[tail.len() - 12..].to_vec();
    }
    let _ = run_git_bisect_cmd_raw(workspace, &["bisect", "reset"], git_timeout()).await;
    Ok(GitBisectState {
        active: false,
        current_hash: String::new(),
        current_subject: String::new(),
        steps_hint: hint,
        log_tail: tail,
        culprit_commit: culprit,
    })
}
