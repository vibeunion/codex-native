use anyhow::{bail, Context, Result};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub branch: String,
    pub base_branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeApplyResult {
    pub applied_files: usize,
    pub patch_bytes: usize,
    pub committed_in_worktree: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeMergeStrategy {
    ApplyPatch,
    SquashCommit,
    MergeCommit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeMergeResult {
    pub applied_files: usize,
    pub strategy: WorktreeMergeStrategy,
    pub conflicts: Vec<String>,
    pub summary: String,
}

pub fn find_worktree_setup_script(repo_dir: &Path) -> Option<PathBuf> {
    for rel in [
        ".codex/worktree-setup.sh",
        ".codex/setup.sh",
        ".pi/worktree-setup.sh",
    ] {
        let candidate = repo_dir.join(rel);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn read_worktree_setup_script(repo_dir: &Path) -> (PathBuf, String) {
    if let Some(existing) = find_worktree_setup_script(repo_dir) {
        let body = std::fs::read_to_string(&existing).unwrap_or_default();
        return (existing, body);
    }
    let default_path = repo_dir.join(".codex").join("worktree-setup.sh");
    let template = "#!/bin/sh\n# Runs automatically when creating a new thread Worktree.\n# Available env: $CODEX_REPO_ROOT, $CODEX_WORKTREE_DIR\nset -e\nif [ -f \"$CODEX_REPO_ROOT/.env\" ] && [ ! -f \"$CODEX_WORKTREE_DIR/.env\" ]; then\n  cp \"$CODEX_REPO_ROOT/.env\" \"$CODEX_WORKTREE_DIR/.env\"\nfi\n".to_string();
    (default_path, template)
}

pub fn write_worktree_setup_script(repo_dir: &Path, content: &str) -> Result<PathBuf> {
    let path = repo_dir.join(".codex").join("worktree-setup.sh");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, content)
        .with_context(|| format!("Failed to write setup script {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut perms = std::fs::metadata(&path)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms)?;
    }
    Ok(path)
}

pub fn run_worktree_setup_script(repo_dir: &Path, worktree_dir: &Path) -> Result<Option<String>> {
    let Some(script) = find_worktree_setup_script(repo_dir) else {
        return Ok(None);
    };
    let output = Command::new("sh")
        .arg(&script)
        .current_dir(worktree_dir)
        .env("CODEX_REPO_ROOT", repo_dir)
        .env("CODEX_WORKTREE_DIR", worktree_dir)
        .output()
        .with_context(|| format!("Failed to execute worktree setup script {}", script.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!(
            "Worktree setup script {} failed: {stderr}",
            script.display()
        );
    }
    Ok(Some(String::from_utf8_lossy(&output.stdout).trim().to_string()))
}

fn run_git_raw(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .with_context(|| format!("Failed to execute git {:?} in {}", args, dir.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        bail!("git {} failed: {}", args.join(" "), detail);
    }
    Ok(output.stdout)
}

fn run_git(dir: &Path, args: &[&str]) -> Result<String> {
    let bytes = run_git_raw(dir, args)?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub fn is_git_repo(dir: &Path) -> bool {
    dir.exists()
        && run_git(dir, &["rev-parse", "--is-inside-work-tree"])
            .is_ok_and(|out| out.eq_ignore_ascii_case("true"))
}

pub fn repo_root(dir: &Path) -> Result<PathBuf> {
    let top = run_git(dir, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(top))
}

pub fn current_branch(dir: &Path) -> Result<String> {
    let branch = run_git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if branch != "HEAD" && !branch.is_empty() {
        return Ok(branch);
    }
    if let Ok(sym) = run_git(dir, &["symbolic-ref", "--short", "HEAD"]) {
        if !sym.is_empty() {
            return Ok(sym);
        }
    }
    run_git(dir, &["rev-parse", "--short", "HEAD"])
}

pub fn list_branches(dir: &Path) -> Result<Vec<String>> {
    let raw = run_git(dir, &["branch", "--format=%(refname:short)"])?;
    let mut branches: Vec<String> = raw
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    branches.sort();
    branches.dedup();
    Ok(branches)
}

pub fn checkout_branch(dir: &Path, branch: &str) -> Result<()> {
    let trimmed = branch.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.contains("..") {
        bail!("Invalid branch name: {branch}");
    }
    run_git(dir, &["checkout", trimmed])?;
    Ok(())
}

fn sanitize_slug(raw: &str) -> String {
    let slug: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}

fn default_worktrees_root(repo_root: &Path) -> PathBuf {
    let base = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let mut hasher = DefaultHasher::new();
    repo_root.hash(&mut hasher);
    let hash = hasher.finish();
    let name = repo_root
        .file_name()
        .and_then(|n| n.to_str())
        .map(sanitize_slug)
        .unwrap_or_else(|| "repo".into());
    base.join(".codex-native")
        .join("worktrees")
        .join(format!("{name}-{hash:08x}"))
}

pub fn create_thread_worktree(repo_dir: &Path, session_id: &str) -> Result<WorktreeInfo> {
    let root = repo_root(repo_dir)?;
    let worktrees_root = default_worktrees_root(&root);
    create_thread_worktree_in(&root, session_id, &worktrees_root)
}

pub fn create_thread_worktree_in(
    repo_dir: &Path,
    session_id: &str,
    worktrees_root: &Path,
) -> Result<WorktreeInfo> {
    let root = repo_root(repo_dir)?;
    if run_git(&root, &["rev-parse", "--verify", "HEAD"]).is_err() {
        bail!("Git repository has no commits yet; create an initial commit before creating a worktree.");
    }
    let base_branch = current_branch(&root)?;
    let slug = sanitize_slug(session_id);
    std::fs::create_dir_all(worktrees_root).with_context(|| {
        format!(
            "Failed to create worktrees directory {}",
            worktrees_root.display()
        )
    })?;

    let mut suffix = slug.clone();
    let mut branch = format!("codex/{suffix}");
    let mut wt_path = worktrees_root.join(format!("wt-{suffix}"));
    if wt_path.exists()
        || run_git(&root, &["show-ref", "--verify", &format!("refs/heads/{branch}")]).is_ok()
    {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        suffix = format!("{slug}-{ts}");
        branch = format!("codex/{suffix}");
        wt_path = worktrees_root.join(format!("wt-{suffix}"));
    }

    let wt_str = wt_path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Worktree path is not valid UTF-8"))?;
    run_git(&root, &["worktree", "add", "-b", &branch, wt_str, "HEAD"])?;
    let canonical = std::fs::canonicalize(&wt_path).unwrap_or(wt_path);
    Ok(WorktreeInfo {
        path: canonical,
        branch,
        base_branch,
    })
}

/// Creates a new isolated thread worktree and carries over tracked + untracked local changes from `repo_dir`.
pub fn create_worktree_with_local_changes(repo_dir: &Path, label: &str) -> Result<WorktreeInfo> {
    let root = repo_root(repo_dir)?;
    let tracked_patch = run_git_raw(&root, &["diff", "--binary", "HEAD"]).unwrap_or_default();
    let untracked_raw = run_git_raw(&root, &["ls-files", "--others", "--exclude-standard", "-z"])
        .unwrap_or_default();
    let untracked_paths: Vec<String> = untracked_raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();

    let info = create_thread_worktree(&root, label)?;

    if !tracked_patch.is_empty() {
        let mut child = Command::new("git")
            .args(["apply", "--whitespace=nowarn", "-"])
            .current_dir(&info.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Failed to start git apply for worktree handoff")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&tracked_patch)?;
        }
        let out = child.wait_with_output()?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            bail!("Worktree created, but failed to migrate tracked changes: {err}");
        }
    }

    for rel in untracked_paths {
        let src = root.join(&rel);
        let dst = info.path.join(&rel);
        if src.is_file() {
            if let Some(parent) = dst.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::copy(&src, &dst);
        }
    }

    Ok(info)
}

/// Rebases the worktree branch onto `base_branch`, automatically aborting cleanly if conflicts arise.
pub fn rebase_worktree_onto_base(worktree_dir: &Path, base_branch: &str) -> Result<String> {
    if !worktree_dir.exists() {
        bail!("Worktree directory does not exist: {}", worktree_dir.display());
    }
    if worktree_has_changes(worktree_dir)? {
        bail!("Worktree has uncommitted changes; commit or stash before rebasing onto {base_branch}");
    }
    let out = Command::new("git")
        .args(["rebase", base_branch])
        .current_dir(worktree_dir)
        .output()
        .context("Failed to start git rebase")?;
    if !out.status.success() {
        let _ = Command::new("git")
            .args(["rebase", "--abort"])
            .current_dir(worktree_dir)
            .output();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        bail!("Rebase onto {base_branch} hit conflicts and was aborted cleanly: {detail}");
    }
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if stdout.is_empty() {
        format!("Rebased cleanly onto {base_branch}")
    } else {
        stdout
    })
}

pub fn worktree_has_changes(worktree_dir: &Path) -> Result<bool> {
    let status = run_git(worktree_dir, &["status", "--porcelain"])?;
    Ok(!status.is_empty())
}

pub fn apply_worktree_to_base(
    worktree_dir: &Path,
    base_dir: &Path,
    base_branch: &str,
) -> Result<WorktreeApplyResult> {
    if !worktree_dir.exists() {
        bail!("Worktree directory does not exist: {}", worktree_dir.display());
    }
    let mut committed_in_worktree = false;
    if worktree_has_changes(worktree_dir)? {
        run_git(worktree_dir, &["add", "-A"])?;
        run_git(
            worktree_dir,
            &[
                "-c",
                "user.name=Codex Native",
                "-c",
                "user.email=codex-native@local",
                "commit",
                "--no-verify",
                "-m",
                "chore(worktree): snapshot changes for apply",
            ],
        )?;
        committed_in_worktree = true;
    }

    let range = format!("{base_branch}..HEAD");
    let changed_files = run_git(worktree_dir, &["diff", "--name-only", &range])?;
    let applied_files = changed_files
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .count();
    let patch = run_git_raw(worktree_dir, &["diff", "--binary", &range])?;
    let patch_bytes = patch.len();
    if patch.is_empty() {
        return Ok(WorktreeApplyResult {
            applied_files: 0,
            patch_bytes: 0,
            committed_in_worktree,
        });
    }

    let mut child = Command::new("git")
        .args(["apply", "--whitespace=nowarn", "-"])
        .current_dir(base_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to start git apply")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(&patch)
            .context("Failed to write patch to git apply")?;
    }
    let output = child.wait_with_output().context("Failed waiting for git apply")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!("Failed to apply worktree patch to base branch: {stderr}");
    }

    Ok(WorktreeApplyResult {
        applied_files,
        patch_bytes,
        committed_in_worktree,
    })
}

pub fn merge_worktree_to_base(
    worktree_dir: &Path,
    base_dir: &Path,
    branch: &str,
    base_branch: &str,
    strategy: WorktreeMergeStrategy,
    commit_message: Option<&str>,
) -> Result<WorktreeMergeResult> {
    if strategy == WorktreeMergeStrategy::ApplyPatch {
        let res = apply_worktree_to_base(worktree_dir, base_dir, base_branch)?;
        return Ok(WorktreeMergeResult {
            applied_files: res.applied_files,
            strategy,
            conflicts: Vec::new(),
            summary: format!("Applied {} file(s) as patch onto {base_branch}", res.applied_files),
        });
    }

    if worktree_has_changes(worktree_dir)? {
        run_git(worktree_dir, &["add", "-A"])?;
        run_git(
            worktree_dir,
            &[
                "-c",
                "user.name=Codex Native",
                "-c",
                "user.email=codex-native@local",
                "commit",
                "--no-verify",
                "-m",
                "chore(worktree): snapshot changes before merge",
            ],
        )?;
    }

    checkout_branch(base_dir, base_branch)?;
    let changed_files = run_git(worktree_dir, &["diff", "--name-only", &format!("{base_branch}..HEAD")])
        .unwrap_or_default();
    let applied_files = changed_files
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .count();

    let merge_args: Vec<&str> = match strategy {
        WorktreeMergeStrategy::SquashCommit => vec!["merge", "--squash", branch],
        WorktreeMergeStrategy::MergeCommit => vec!["merge", "--no-ff", "--no-edit", branch],
        WorktreeMergeStrategy::ApplyPatch => unreachable!(),
    };

    let merge_out = Command::new("git")
        .args(["-c", "user.name=Codex Native", "-c", "user.email=codex-native@local"])
        .args(&merge_args)
        .current_dir(base_dir)
        .output()
        .context("Failed to start git merge")?;

    if !merge_out.status.success() {
        let unmerged = run_git(base_dir, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
        let conflicts: Vec<String> = unmerged
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        if !conflicts.is_empty() {
            return Ok(WorktreeMergeResult {
                applied_files,
                strategy,
                conflicts,
                summary: format!("Merge conflicts detected when merging {branch} into {base_branch}"),
            });
        }
        let stderr = String::from_utf8_lossy(&merge_out.stderr).trim().to_string();
        bail!("git merge failed: {stderr}");
    }

    if strategy == WorktreeMergeStrategy::SquashCommit {
        let msg = commit_message
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .unwrap_or("chore: merge worktree changes");
        let staged = run_git(base_dir, &["diff", "--cached", "--name-only"]).unwrap_or_default();
        if !staged.trim().is_empty() {
            run_git(
                base_dir,
                &[
                    "-c",
                    "user.name=Codex Native",
                    "-c",
                    "user.email=codex-native@local",
                    "commit",
                    "-m",
                    msg,
                ],
            )?;
        }
    }

    Ok(WorktreeMergeResult {
        applied_files,
        strategy,
        conflicts: Vec::new(),
        summary: format!(
            "Merged {} ({} file(s)) into {} via {:?}",
            branch, applied_files, base_branch, strategy
        ),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub branch: String,
    pub head: String,
    pub is_main: bool,
    pub is_prunable: bool,
    pub dirty_files: usize,
    pub disk_bytes: u64,
    pub merged_into_base: bool,
}

fn bounded_dir_bytes(dir: &Path, max_files: usize) -> u64 {
    let mut total = 0u64;
    let mut seen = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            if seen >= max_files {
                return total;
            }
            seen += 1;
            let p = entry.path();
            let name = entry.file_name();
            if name == ".git" || name == "target" || name == "node_modules" {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if meta.is_dir() {
                    stack.push(p);
                } else {
                    total = total.saturating_add(meta.len());
                }
            }
        }
    }
    total
}

pub fn list_worktree_entries(repo_dir: &Path) -> Result<Vec<WorktreeEntry>> {
    if !is_git_repo(repo_dir) {
        return Ok(Vec::new());
    }
    let porcelain = run_git(repo_dir, &["worktree", "list", "--porcelain"])?;
    let merged_raw = run_git(repo_dir, &["branch", "--format=%(refname:short)", "--merged", "HEAD"])
        .unwrap_or_default();
    let merged_set: std::collections::HashSet<&str> = merged_raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let canonical_repo = std::fs::canonicalize(repo_dir).unwrap_or_else(|_| repo_dir.to_path_buf());

    let mut entries = Vec::new();
    let mut cur_path: Option<PathBuf> = None;
    let mut cur_head = String::new();
    let mut cur_branch = String::new();
    let mut cur_prunable = false;

    let flush = |entries: &mut Vec<WorktreeEntry>,
                 cur_path: &mut Option<PathBuf>,
                 cur_head: &mut String,
                 cur_branch: &mut String,
                 cur_prunable: &mut bool| {
        if let Some(path) = cur_path.take() {
            let canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            let is_main = canon == canonical_repo || entries.is_empty();
            let dirty_files = if path.exists() {
                run_git(&path, &["status", "--porcelain"])
                    .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
                    .unwrap_or(0)
            } else {
                0
            };
            let disk_bytes = if path.exists() && !is_main {
                bounded_dir_bytes(&path, 1500)
            } else {
                0
            };
            let branch = std::mem::take(cur_branch);
            let merged_into_base = !is_main && !branch.is_empty() && merged_set.contains(branch.as_str());
            entries.push(WorktreeEntry {
                path,
                branch,
                head: std::mem::take(cur_head),
                is_main,
                is_prunable: *cur_prunable,
                dirty_files,
                disk_bytes,
                merged_into_base,
            });
            *cur_prunable = false;
        }
    };

    for line in porcelain.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(
                &mut entries,
                &mut cur_path,
                &mut cur_head,
                &mut cur_branch,
                &mut cur_prunable,
            );
            continue;
        }
        if let Some(p) = trimmed.strip_prefix("worktree ") {
            cur_path = Some(PathBuf::from(p.trim()));
        } else if let Some(h) = trimmed.strip_prefix("HEAD ") {
            cur_head = h.trim().chars().take(8).collect();
        } else if let Some(b) = trimmed.strip_prefix("branch ") {
            let b = b.trim();
            cur_branch = b.strip_prefix("refs/heads/").unwrap_or(b).to_string();
        } else if trimmed.starts_with("prunable") {
            cur_prunable = true;
        }
    }
    flush(
        &mut entries,
        &mut cur_path,
        &mut cur_head,
        &mut cur_branch,
        &mut cur_prunable,
    );

    Ok(entries)
}

pub fn prune_merged_worktrees(repo_dir: &Path) -> Result<Vec<PathBuf>> {
    let entries = list_worktree_entries(repo_dir)?;
    let mut removed = Vec::new();
    for entry in entries {
        if entry.is_main {
            continue;
        }
        if entry.is_prunable || (entry.merged_into_base && entry.dirty_files == 0) {
            let branch_opt = if entry.branch.is_empty() {
                None
            } else {
                Some(entry.branch.as_str())
            };
            if remove_thread_worktree(repo_dir, &entry.path, branch_opt, entry.merged_into_base).is_ok() {
                removed.push(entry.path);
            }
        }
    }
    let _ = run_git(repo_dir, &["worktree", "prune"]);
    Ok(removed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeHealth {
    pub path: PathBuf,
    pub branch: String,
    pub ahead_of_base: usize,
    pub behind_base: usize,
    pub dirty_files: usize,
    pub is_stale: bool,
    pub last_commit_age_days: Option<u64>,
}

pub fn inspect_worktree_health(repo_dir: &Path, base_branch: &str) -> Result<Vec<WorktreeHealth>> {
    let entries = list_worktree_entries(repo_dir)?;
    let base = if base_branch.trim().is_empty() {
        "main"
    } else {
        base_branch.trim()
    };
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let (ahead_of_base, behind_base) = if !entry.is_main && entry.path.exists() {
            let range = format!("{base}...HEAD");
            run_git(&entry.path, &["rev-list", "--left-right", "--count", &range])
                .ok()
                .and_then(|s| {
                    let mut parts = s.split_whitespace();
                    let behind = parts.next()?.parse::<usize>().ok()?;
                    let ahead = parts.next()?.parse::<usize>().ok()?;
                    Some((ahead, behind))
                })
                .unwrap_or((0, 0))
        } else {
            (0, 0)
        };

        let last_commit_age_days = if entry.path.exists() {
            run_git(&entry.path, &["log", "-1", "--format=%ct"])
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map(|ts| now_secs.saturating_sub(ts) / 86_400)
        } else {
            None
        };

        let is_stale = !entry.is_main
            && (entry.is_prunable
                || (entry.dirty_files == 0
                    && (entry.merged_into_base
                        || last_commit_age_days.is_some_and(|days| days >= 7))));

        out.push(WorktreeHealth {
            path: entry.path,
            branch: entry.branch,
            ahead_of_base,
            behind_base,
            dirty_files: entry.dirty_files,
            is_stale,
            last_commit_age_days,
        });
    }
    Ok(out)
}

pub fn sync_worktree_from_base(wt_path: &Path, base_branch: &str, rebase: bool) -> Result<String> {
    if !wt_path.exists() {
        bail!("Worktree path does not exist: {}", wt_path.display());
    }
    let dirty = run_git(wt_path, &["status", "--porcelain"])
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0);
    if dirty > 0 {
        bail!(
            "Worktree '{}' has {} uncommitted file(s); commit or stash before syncing.",
            wt_path.display(),
            dirty
        );
    }
    let base = if base_branch.trim().is_empty() {
        "main"
    } else {
        base_branch.trim()
    };
    if rebase {
        if let Err(err) = run_git(wt_path, &["rebase", base]) {
            let _ = run_git(wt_path, &["rebase", "--abort"]);
            bail!("Rebase onto '{base}' hit conflicts and was aborted cleanly: {err}");
        }
        Ok(format!(
            "Rebased worktree '{}' cleanly onto '{base}'.",
            wt_path.display()
        ))
    } else {
        if let Err(err) = run_git(wt_path, &["merge", "--no-edit", base]) {
            let _ = run_git(wt_path, &["merge", "--abort"]);
            bail!("Merge from '{base}' hit conflicts and was aborted cleanly: {err}");
        }
        Ok(format!(
            "Merged '{base}' cleanly into worktree '{}'.",
            wt_path.display()
        ))
    }
}

pub fn prune_stale_worktrees(
    repo_dir: &Path,
    base_branch: &str,
    max_age_days: u64,
) -> Result<Vec<PathBuf>> {
    let health = inspect_worktree_health(repo_dir, base_branch)?;
    let entries = list_worktree_entries(repo_dir)?;
    let mut removed = Vec::new();
    for item in health {
        let Some(entry) = entries.iter().find(|e| e.path == item.path) else {
            continue;
        };
        if entry.is_main {
            continue;
        }
        let aged_out = item
            .last_commit_age_days
            .is_some_and(|days| days >= max_age_days);
        if entry.is_prunable
            || (item.dirty_files == 0 && (entry.merged_into_base || aged_out))
        {
            let branch_opt = (!entry.branch.is_empty()).then_some(entry.branch.as_str());
            if remove_thread_worktree(
                repo_dir,
                &entry.path,
                branch_opt,
                entry.merged_into_base,
            )
            .is_ok()
            {
                removed.push(entry.path.clone());
            }
        }
    }
    let _ = run_git(repo_dir, &["worktree", "prune"]);
    Ok(removed)
}

pub fn create_worktree_for_pr(repo_dir: &Path, pr_number: u64) -> Result<WorktreeInfo> {
    if !is_git_repo(repo_dir) {
        bail!("Current workspace is not a git repository");
    }
    let base_branch = current_branch(repo_dir)?;
    let branch = format!("pr-{pr_number}-review");
    let fetch_ref = format!("pull/{pr_number}/head:{branch}");
    // Force update local PR branch ref cleanly
    let _ = run_git(repo_dir, &["branch", "-D", &branch]);
    run_git(repo_dir, &["fetch", "origin", &fetch_ref])?;

    let wt_root = default_worktrees_root(repo_dir);
    let repo_name = repo_dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(sanitize_slug)
        .unwrap_or_else(|| "repo".into());
    let dest = wt_root.join(format!("{repo_name}-pr-{pr_number}"));
    if dest.exists() {
        let _ = remove_thread_worktree(repo_dir, &dest, None, false);
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let dest_str = dest
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Worktree path is not valid UTF-8"))?;
    run_git(repo_dir, &["worktree", "add", dest_str, &branch])?;
    let _ = run_worktree_setup_script(repo_dir, &dest);

    Ok(WorktreeInfo {
        path: dest,
        branch,
        base_branch,
    })
}

pub fn remove_thread_worktree(
    repo_dir: &Path,
    worktree_dir: &Path,
    branch: Option<&str>,
    delete_branch: bool,
) -> Result<()> {
    if worktree_dir.exists() {
        let wt_str = worktree_dir
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Worktree path is not valid UTF-8"))?;
        if run_git(repo_dir, &["worktree", "remove", "--force", wt_str]).is_err() {
            let _ = std::fs::remove_dir_all(worktree_dir);
            let _ = run_git(repo_dir, &["worktree", "prune"]);
        }
    } else if is_git_repo(repo_dir) {
        let _ = run_git(repo_dir, &["worktree", "prune"]);
    }

    if delete_branch {
        if let Some(branch_name) = branch.map(str::trim).filter(|b| !b.is_empty()) {
            let _ = run_git(repo_dir, &["branch", "-D", branch_name]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn init_temp_repo() -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        let root = dir.path();
        run_git(root, &["init"]).unwrap();
        run_git(root, &["config", "user.name", "Test User"]).unwrap();
        run_git(root, &["config", "user.email", "test@example.com"]).unwrap();
        fs::write(root.join("README.md"), "hello\n").unwrap();
        run_git(root, &["add", "."]).unwrap();
        run_git(root, &["commit", "-m", "initial"]).unwrap();
        dir
    }

    #[test]
    fn create_apply_and_remove_worktree_round_trip() {
        let repo = init_temp_repo();
        let wt_root = tempdir().unwrap();
        assert!(is_git_repo(repo.path()));
        let base_branch = current_branch(repo.path()).unwrap();

        let info = create_thread_worktree_in(repo.path(), "thread-1", wt_root.path()).unwrap();
        assert!(info.path.exists());
        assert_eq!(info.base_branch, base_branch);
        assert!(info.branch.starts_with("codex/thread-1"));

        fs::write(info.path.join("README.md"), "hello from worktree\n").unwrap();
        fs::write(info.path.join("added.txt"), "new file\n").unwrap();
        assert!(worktree_has_changes(&info.path).unwrap());

        // Base repo remains untouched until apply
        assert_eq!(fs::read_to_string(repo.path().join("README.md")).unwrap(), "hello\n");
        assert!(!repo.path().join("added.txt").exists());

        let applied = apply_worktree_to_base(&info.path, repo.path(), &info.base_branch).unwrap();
        assert_eq!(applied.applied_files, 2);
        assert!(applied.patch_bytes > 0);
        assert!(applied.committed_in_worktree);
        assert_eq!(
            fs::read_to_string(repo.path().join("README.md")).unwrap(),
            "hello from worktree\n"
        );
        assert_eq!(
            fs::read_to_string(repo.path().join("added.txt")).unwrap(),
            "new file\n"
        );

        remove_thread_worktree(repo.path(), &info.path, Some(&info.branch), true).unwrap();
        assert!(!info.path.exists());
        assert!(!list_branches(repo.path())
            .unwrap()
            .contains(&info.branch));
    }

    #[test]
    fn branch_listing_and_checkout_work() {
        let repo = init_temp_repo();
        let initial = current_branch(repo.path()).unwrap();
        run_git(repo.path(), &["checkout", "-b", "feature/demo"]).unwrap();
        assert_eq!(current_branch(repo.path()).unwrap(), "feature/demo");
        let branches = list_branches(repo.path()).unwrap();
        assert!(branches.contains(&initial));
        assert!(branches.contains(&"feature/demo".to_string()));
        checkout_branch(repo.path(), &initial).unwrap();
        assert_eq!(current_branch(repo.path()).unwrap(), initial);
    }

    #[test]
    fn setup_script_and_squash_merge_work() {
        let repo = init_temp_repo();
        let wt_root = tempdir().unwrap();
        let codex_dir = repo.path().join(".codex");
        fs::create_dir_all(&codex_dir).unwrap();
        fs::write(
            codex_dir.join("worktree-setup.sh"),
            "echo setup_ran > setup_marker.txt\n",
        )
        .unwrap();

        let initial = current_branch(repo.path()).unwrap();
        let info = create_thread_worktree_in(repo.path(), "wt-squash", wt_root.path()).unwrap();
        let setup_res = run_worktree_setup_script(repo.path(), &info.path).unwrap();
        assert!(setup_res.is_some());
        assert!(info.path.join("setup_marker.txt").exists());

        fs::write(info.path.join("feature.txt"), "squash feature\n").unwrap();
        let merged = merge_worktree_to_base(
            &info.path,
            repo.path(),
            &info.branch,
            &initial,
            WorktreeMergeStrategy::SquashCommit,
            Some("feat: squashed worktree"),
        )
        .unwrap();
        assert!(merged.conflicts.is_empty());
        assert!(merged.applied_files >= 1);
        assert!(repo.path().join("feature.txt").exists());
        let log = run_git(repo.path(), &["log", "-1", "--pretty=%s"]).unwrap();
        assert_eq!(log, "feat: squashed worktree");
    }

    #[test]
    fn lists_and_prunes_merged_worktrees() {
        let repo = init_temp_repo();
        let wt_root = tempdir().unwrap();
        let info = create_thread_worktree_in(repo.path(), "wt-list", wt_root.path()).unwrap();
        let entries = list_worktree_entries(repo.path()).unwrap();
        assert!(entries.len() >= 2);
        assert!(entries.iter().any(|e| e.branch == info.branch && !e.is_main));

        // Worktree starts at base HEAD, so it is clean & merged -> prune removes it.
        let pruned = prune_merged_worktrees(repo.path()).unwrap();
        assert!(pruned.iter().any(|p| p == &info.path || p.ends_with(info.path.file_name().unwrap())));
    }
}
