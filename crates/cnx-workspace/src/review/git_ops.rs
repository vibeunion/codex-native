use super::*;

pub async fn init_repository(workspace: &Path) -> Result<String> {
    let bytes = git(workspace, &["init"]).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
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

fn validate_stash_ref(raw: &str) -> Result<&str> {
    let r = if raw.trim().is_empty() {
        "stash@{0}"
    } else {
        raw.trim()
    };
    anyhow::ensure!(
        !r.is_empty()
            && !r.starts_with('-')
            && !r.contains('\0')
            && !r.chars().any(char::is_whitespace)
            && !r.contains("..")
            && r.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, '{' | '}' | '_' | '-' | '@' | '/' | '.' | '~' | '^')
            }),
        "Invalid stash reference: {r}"
    );
    Ok(r)
}

pub async fn stash_pop(workspace: &Path, reference: &str) -> Result<String> {
    let args: Vec<&str> = if reference.trim().is_empty() {
        vec!["stash", "pop"]
    } else {
        let r = validate_stash_ref(reference)?;
        vec!["stash", "pop", r]
    };
    let bytes = git(workspace, &args).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn stash_drop(workspace: &Path, reference: &str) -> Result<String> {
    let r = validate_stash_ref(reference)?;
    let bytes = git(workspace, &["stash", "drop", r]).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn list_recent_commits(workspace: &Path, limit: usize) -> Vec<GitCommitEntry> {
    let max_n = limit.clamp(1, 50).to_string();
    let Ok(bytes) = git(
        workspace,
        &["log", "-n", &max_n, "--format=%H\t%h\t%s\t%an\t%cs\t%G?"],
    )
    .await
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.splitn(6, '\t').collect();
            if parts.len() < 5 {
                return None;
            }
            Some(GitCommitEntry {
                hash: parts[0].to_string(),
                short_hash: parts[1].to_string(),
                subject: parts[2].to_string(),
                author: parts[3].to_string(),
                date: parts[4].to_string(),
                sig_status: parts.get(5).copied().unwrap_or("").trim().to_string(),
            })
        })
        .collect()
}

pub async fn revert_commit(workspace: &Path, hash: &str) -> Result<String> {
    let clean = validate_git_ref_arg(hash)?;
    let bytes = git(workspace, &["revert", "--no-edit", clean]).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn cherry_pick_commit(workspace: &Path, hash: &str) -> Result<String> {
    let clean = validate_git_ref_arg(hash)?;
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
    let r = validate_stash_ref(reference)?;
    let bytes = git(workspace, &["stash", "show", "-p", r]).await?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitRemoteEntry {
    pub name: String,
    pub fetch_url: String,
    pub push_url: String,
}

pub fn parse_git_remotes(raw: &str) -> Vec<GitRemoteEntry> {
    let mut order: Vec<String> = Vec::new();
    let mut map: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        let Some(url) = parts.next() else {
            continue;
        };
        let kind = parts.next().unwrap_or("");
        if !map.contains_key(name) {
            order.push(name.to_string());
        }
        let entry = map.entry(name.to_string()).or_default();
        if kind.contains("push") {
            entry.1 = url.to_string();
        } else {
            entry.0 = url.to_string();
        }
    }
    order
        .into_iter()
        .map(|name| {
            let (fetch_url, push_url) = map.remove(&name).unwrap_or_default();
            GitRemoteEntry {
                name,
                fetch_url: fetch_url.clone(),
                push_url: if push_url.is_empty() {
                    fetch_url
                } else {
                    push_url
                },
            }
        })
        .collect()
}

pub async fn list_git_remotes(workspace: &Path) -> Vec<GitRemoteEntry> {
    let Ok(raw) = git(workspace, &["remote", "-v"]).await else {
        return Vec::new();
    };
    parse_git_remotes(&String::from_utf8_lossy(&raw))
}

pub async fn add_or_set_git_remote(workspace: &Path, name: &str, url: &str) -> Result<String> {
    let clean_name = name.trim();
    let clean_url = url.trim();
    anyhow::ensure!(
        !clean_name.is_empty()
            && !clean_name.starts_with('-')
            && !clean_name.contains('\0')
            && !clean_name.chars().any(char::is_whitespace),
        "Invalid remote name"
    );
    anyhow::ensure!(
        !clean_url.is_empty()
            && !clean_url.starts_with('-')
            && !clean_url.contains('\0')
            && !clean_url.chars().any(char::is_whitespace)
            && !clean_url.to_ascii_lowercase().starts_with("ext::"),
        "Invalid remote URL"
    );
    let existing = list_git_remotes(workspace).await;
    if existing.iter().any(|r| r.name == clean_name) {
        let _ = git(
            workspace,
            &["remote", "set-url", "--", clean_name, clean_url],
        )
        .await?;
        Ok(format!("Updated remote {clean_name} -> {clean_url}"))
    } else {
        let _ = git(workspace, &["remote", "add", "--", clean_name, clean_url]).await?;
        Ok(format!("Added remote {clean_name} -> {clean_url}"))
    }
}

pub async fn remove_git_remote(workspace: &Path, name: &str) -> Result<String> {
    let clean_name = name.trim();
    anyhow::ensure!(
        !clean_name.is_empty()
            && !clean_name.starts_with('-')
            && !clean_name.contains('\0')
            && !clean_name.chars().any(char::is_whitespace),
        "Invalid remote name"
    );
    let _ = git(workspace, &["remote", "remove", clean_name]).await?;
    Ok(format!("Removed remote {clean_name}"))
}

pub async fn fetch_prune_remote(workspace: &Path, name: &str) -> Result<String> {
    let clean_name = name.trim();
    anyhow::ensure!(
        !clean_name.is_empty()
            && !clean_name.starts_with('-')
            && !clean_name.contains('\0')
            && !clean_name.chars().any(char::is_whitespace),
        "Invalid remote name"
    );
    let _ = git(workspace, &["fetch", "--prune", "--", clean_name]).await?;
    Ok(format!("Fetched & pruned {clean_name}"))
}

pub async fn squash_recent_commits(
    workspace: &Path,
    count: usize,
    message: &str,
) -> Result<String> {
    anyhow::ensure!((2..=50).contains(&count), "Squash count must be 2..=50");
    let clean_msg = message.trim();
    anyhow::ensure!(!clean_msg.is_empty(), "Commit message is required");
    anyhow::ensure!(
        !is_rebase_in_progress(workspace),
        "Cannot squash while rebase is in progress"
    );
    let target_ref = format!("HEAD~{count}");
    let _ = git(workspace, &["rev-parse", "--verify", &target_ref])
        .await
        .with_context(|| format!("Not enough commits to squash {count}"))?;
    let _ = git(workspace, &["reset", "--soft", &target_ref]).await?;
    let _ = git(workspace, &["commit", "-m", clean_msg]).await?;
    Ok(format!("Squashed {count} commits into: {clean_msg}"))
}

pub async fn branch_state(workspace: &Path) -> (Vec<String>, String) {
    let ws = workspace.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let branches = cnx_integrations::worktree::list_branches(&ws).unwrap_or_default();
        let active = cnx_integrations::worktree::current_branch(&ws).unwrap_or_default();
        (branches, active)
    })
    .await
    .unwrap_or_default()
}

pub async fn switch_branch(workspace: &Path, branch: String) -> Result<()> {
    let ws = workspace.to_path_buf();
    tokio::task::spawn_blocking(move || cnx_integrations::worktree::checkout_branch(&ws, &branch))
        .await
        .context("Branch switch task panicked")?
}

pub async fn upstream_sync_status(workspace: &Path) -> Option<UpstreamSyncStatus> {
    let upstream_raw = git(
        workspace,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .await
    .ok()?;
    let upstream = String::from_utf8_lossy(&upstream_raw).trim().to_string();
    if upstream.is_empty() {
        return None;
    }
    let counts_raw = git(
        workspace,
        &["rev-list", "--left-right", "--count", "@{u}...HEAD"],
    )
    .await
    .ok()?;
    let counts = String::from_utf8_lossy(&counts_raw);
    let mut parts = counts.split_whitespace();
    let behind = parts.next()?.parse::<usize>().ok()?;
    let ahead = parts.next()?.parse::<usize>().ok()?;
    Some(UpstreamSyncStatus {
        upstream,
        ahead,
        behind,
    })
}

pub async fn fetch_remote(workspace: &Path) -> Result<String> {
    let out_raw = git(workspace, &["fetch", "--prune"]).await?;
    let out = String::from_utf8_lossy(&out_raw);
    let trimmed = out.trim();
    Ok(if trimmed.is_empty() {
        "Fetched remotes (--prune)".to_string()
    } else {
        trimmed.to_string()
    })
}

pub async fn pull_current_branch(workspace: &Path) -> Result<String> {
    let out_raw = git(workspace, &["pull", "--rebase", "--autostash"]).await?;
    let out = String::from_utf8_lossy(&out_raw);
    let trimmed = out.trim();
    Ok(if trimmed.is_empty() {
        "Pulled upstream changes".to_string()
    } else {
        trimmed.to_string()
    })
}

pub async fn create_and_checkout_branch(workspace: &Path, name: &str) -> Result<String> {
    let trimmed = name.trim();
    if !is_valid_git_ref_name(trimmed) {
        anyhow::bail!("Invalid branch name: {name}");
    }
    git(workspace, &["checkout", "-b", trimmed]).await?;
    Ok(trimmed.to_string())
}

pub async fn list_git_tags(workspace: &Path, limit: usize) -> Vec<GitTagEntry> {
    let Ok(raw) = git(
        workspace,
        &[
            "tag",
            "-l",
            "--sort=-creatordate",
            "--format=%(refname:short)\t%(objectname:short)\t%(contents:subject)",
        ],
    )
    .await
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&raw)
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let mut parts = trimmed.splitn(3, '\t');
            let name = parts.next()?.trim().to_string();
            let commit = parts.next().unwrap_or("").trim().to_string();
            let message = parts.next().unwrap_or("").trim().to_string();
            if name.is_empty() {
                None
            } else {
                Some(GitTagEntry {
                    name,
                    commit,
                    message,
                })
            }
        })
        .take(limit)
        .collect()
}

pub async fn create_git_tag(workspace: &Path, name: &str, message: &str) -> Result<String> {
    let trimmed = name.trim();
    if !is_valid_git_ref_name(trimmed) {
        anyhow::bail!("Invalid tag name: {name}");
    }
    let msg = message.trim();
    if msg.is_empty() {
        git(workspace, &["tag", trimmed]).await?;
    } else {
        git(workspace, &["tag", "-a", trimmed, "-m", msg]).await?;
    }
    Ok(trimmed.to_string())
}

pub async fn delete_git_tag(workspace: &Path, name: &str) -> Result<()> {
    let trimmed = name.trim();
    if !is_valid_git_ref_name(trimmed) {
        anyhow::bail!("Invalid tag name: {name}");
    }
    git(workspace, &["tag", "-d", trimmed]).await?;
    Ok(())
}

pub async fn push_git_tag(workspace: &Path, name: &str) -> Result<String> {
    let trimmed = name.trim();
    if !is_valid_git_ref_name(trimmed) {
        anyhow::bail!("Invalid tag name: {name}");
    }
    let raw = git(workspace, &["push", "origin", trimmed]).await?;
    let out = String::from_utf8_lossy(&raw).trim().to_string();
    Ok(if out.is_empty() {
        format!("Pushed tag {trimmed}")
    } else {
        out
    })
}

pub async fn append_to_gitignore(workspace: &Path, pattern: &str) -> Result<bool> {
    let clean = pattern
        .trim()
        .trim_start_matches("./")
        .trim_start_matches('/');
    anyhow::ensure!(
        !clean.is_empty() && !clean.contains('\n') && !clean.contains('\r'),
        "Invalid .gitignore pattern"
    );
    let path = workspace.join(".gitignore");
    let mut existing = match tokio::fs::symlink_metadata(&path).await {
        Ok(meta) => {
            anyhow::ensure!(
                !meta.file_type().is_symlink(),
                "Refusing to modify symlinked .gitignore"
            );
            anyhow::ensure!(meta.len() <= 1024 * 1024, ".gitignore exceeds 1 MiB limit");
            tokio::fs::read_to_string(&path).await.unwrap_or_default()
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    if existing.lines().any(|line| line.trim() == clean) {
        return Ok(false);
    }
    if !existing.is_empty() && !existing.ends_with('\n') {
        existing.push('\n');
    }
    existing.push_str(clean);
    existing.push('\n');
    tokio::fs::write(&path, existing).await?;
    Ok(true)
}

pub fn parse_git_submodule_status(raw: &str) -> Vec<GitSubmoduleEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut chars = line.chars();
        let Some(first) = chars.next() else {
            continue;
        };
        let (status, rest) = if matches!(first, ' ' | '-' | '+' | 'U') {
            (first, chars.as_str().trim_start())
        } else {
            (' ', line.trim_start())
        };
        let mut parts = rest.splitn(2, ' ');
        let commit = parts.next().unwrap_or("").trim().to_string();
        let tail = parts.next().unwrap_or("").trim();
        let (path, describe) = if let Some((p, desc)) = tail.split_once(" (") {
            (
                p.trim().to_string(),
                desc.trim_end_matches(')').trim().to_string(),
            )
        } else {
            (tail.to_string(), String::new())
        };
        if !path.is_empty() {
            out.push(GitSubmoduleEntry {
                commit,
                path,
                status,
                describe,
            });
        }
    }
    out
}

pub async fn list_git_submodules(workspace: &Path) -> Vec<GitSubmoduleEntry> {
    if !workspace.join(".gitmodules").is_file() {
        return Vec::new();
    }
    let Ok(raw) = git(workspace, &["submodule", "status"]).await else {
        return Vec::new();
    };
    parse_git_submodule_status(&String::from_utf8_lossy(&raw))
}

pub async fn sync_git_submodules(workspace: &Path) -> Result<String> {
    let raw = git(workspace, &["submodule", "update", "--init", "--recursive"]).await?;
    let text = String::from_utf8_lossy(&raw).trim().to_string();
    Ok(if text.is_empty() {
        "Submodules synced (--init --recursive)".to_string()
    } else {
        text
    })
}

pub async fn prune_merged_local_branches(workspace: &Path) -> Result<Vec<String>> {
    let out_raw = git(workspace, &["branch", "--merged"]).await?;
    let out = String::from_utf8_lossy(&out_raw);
    let mut deleted = Vec::new();
    for raw in out.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("* ")
            || trimmed == "*"
            || trimmed.starts_with("+ ")
            || trimmed.starts_with('(')
        {
            continue;
        }
        if matches!(trimmed, "main" | "master" | "develop" | "dev" | "HEAD") {
            continue;
        }
        if git(workspace, &["branch", "-d", trimmed]).await.is_ok() {
            deleted.push(trimmed.to_string());
        }
    }
    Ok(deleted)
}

pub fn apply_conventional_commit_prefix(current: &str, prefix: &str) -> String {
    let clean_prefix = prefix.trim().trim_end_matches(':');
    if clean_prefix.is_empty() {
        return current.to_string();
    }
    let trimmed = current.trim_start();
    const KNOWN_TYPES: &[&str] = &[
        "feat", "fix", "refactor", "test", "docs", "chore", "perf", "ci", "build", "style",
    ];
    let mut rest = trimmed;
    for kw in KNOWN_TYPES {
        if let Some(after_kw) = trimmed.strip_prefix(kw) {
            if let Some(after_colon) = after_kw.strip_prefix(':') {
                rest = after_colon.trim_start();
                break;
            } else if let Some(after_paren) = after_kw.strip_prefix('(') {
                if let Some(close_idx) = after_paren.find("):") {
                    rest = after_paren[close_idx + 2..].trim_start();
                    break;
                }
            }
        }
    }
    if rest.is_empty() {
        format!("{clean_prefix}: ")
    } else {
        format!("{clean_prefix}: {rest}")
    }
}

pub fn filter_review_files(files: &[String], query: &str) -> Vec<String> {
    let q = query.trim();
    if q.is_empty() {
        return files.to_vec();
    }
    files
        .iter()
        .filter(|f| cnx_protocol::util::contains_ignore_case(f, q))
        .cloned()
        .collect()
}

pub fn is_rebase_in_progress(workspace: &Path) -> bool {
    let dot_git = workspace.join(".git");
    let git_dir = if dot_git.is_dir() {
        Some(dot_git)
    } else if dot_git.is_file() {
        std::fs::read_to_string(&dot_git).ok().and_then(|raw| {
            raw.lines()
                .find_map(|l| l.trim().strip_prefix("gitdir:"))
                .map(|p| {
                    let candidate = Path::new(p.trim());
                    if candidate.is_absolute() {
                        candidate.to_path_buf()
                    } else {
                        workspace.join(candidate)
                    }
                })
        })
    } else {
        None
    };
    let Some(gd) = git_dir else {
        return false;
    };
    gd.join("rebase-merge").exists() || gd.join("rebase-apply").exists()
}

pub async fn rename_current_branch(workspace: &Path, new_name: &str) -> Result<String> {
    let clean = new_name.trim();
    anyhow::ensure!(
        !clean.is_empty()
            && !clean.starts_with('-')
            && !clean.chars().any(char::is_whitespace)
            && !clean.contains(".."),
        "Invalid branch name: {new_name}"
    );
    git(workspace, &["branch", "-m", clean]).await?;
    Ok(clean.to_string())
}

pub async fn delete_local_branch(workspace: &Path, branch: &str, force: bool) -> Result<String> {
    let clean = branch.trim();
    anyhow::ensure!(
        !clean.is_empty() && !clean.starts_with('-') && !clean.chars().any(char::is_whitespace),
        "Invalid branch name: {branch}"
    );
    let (_, current) = branch_state(workspace).await;
    anyhow::ensure!(
        clean != current,
        "Cannot delete currently checked-out branch"
    );
    let flag = if force { "-D" } else { "-d" };
    let bytes = git(workspace, &["branch", flag, clean]).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn rebase_onto_branch(workspace: &Path, target_ref: &str) -> Result<String> {
    let clean = validate_git_ref_arg(target_ref)?;
    let bytes = git(workspace, &["rebase", clean]).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn rebase_continue_or_abort(workspace: &Path, abort: bool) -> Result<String> {
    let bytes = if abort {
        git(workspace, &["rebase", "--abort"]).await?
    } else {
        git(
            workspace,
            &["-c", "core.editor=true", "rebase", "--continue"],
        )
        .await?
    };
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

pub async fn stage_file(workspace: &Path, rel_path: &str) -> Result<()> {
    let clean =
        workspace_relative_path(workspace, rel_path).context("Invalid workspace file path")?;
    git(workspace, &["add", "--", &clean]).await?;
    Ok(())
}

pub async fn unstage_file(workspace: &Path, rel_path: &str) -> Result<()> {
    let clean =
        workspace_relative_path(workspace, rel_path).context("Invalid workspace file path")?;
    if git(workspace, &["reset", "-q", "HEAD", "--", &clean])
        .await
        .is_err()
    {
        git(workspace, &["rm", "--cached", "-q", "--", &clean]).await?;
    }
    Ok(())
}

pub async fn discard_file(workspace: &Path, rel_path: &str, mode: ReviewMode) -> Result<()> {
    let clean =
        workspace_relative_path(workspace, rel_path).context("Invalid workspace file path")?;
    match mode {
        ReviewMode::Untracked => {
            let full = workspace.join(&clean);
            let root = tokio::fs::canonicalize(workspace).await?;
            let meta = tokio::fs::symlink_metadata(&full).await?;
            if meta.file_type().is_symlink() {
                let parent = full
                    .parent()
                    .ok_or_else(|| anyhow::anyhow!("Invalid symlink parent"))?;
                let canon_parent = tokio::fs::canonicalize(parent).await?;
                if !canon_parent.starts_with(&root) {
                    bail!("Symlink parent resolves outside workspace");
                }
                tokio::fs::remove_file(&full).await?;
            } else {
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
        }
        ReviewMode::Staged => {
            let _ = unstage_file(workspace, &clean).await;
            let _ = git(workspace, &["checkout", "--", &clean]).await;
        }
        ReviewMode::Unstaged => {
            git(workspace, &["checkout", "--", &clean]).await?;
        }
        ReviewMode::LastTurn => {
            if git(workspace, &["ls-files", "--error-unmatch", "--", &clean])
                .await
                .is_ok()
            {
                let _ = unstage_file(workspace, &clean).await;
                git(workspace, &["checkout", "HEAD", "--", &clean]).await?;
            } else {
                let full = workspace.join(&clean);
                let root = tokio::fs::canonicalize(workspace).await?;
                if let Ok(canon) = tokio::fs::canonicalize(&full).await {
                    if canon.starts_with(&root) && tokio::fs::metadata(&canon).await?.is_file() {
                        tokio::fs::remove_file(&canon).await?;
                    }
                }
            }
        }
        ReviewMode::Branch => {
            anyhow::bail!("Branch comparison diffs cannot be discarded as working-tree files");
        }
    }
    Ok(())
}

pub fn build_commit_message_prompt(raw_diff: &str) -> String {
    let (redacted, _) =
        cnx_policy::dlp::redact_outbound_text(raw_diff, &cnx_policy::dlp::DlpConfig::default());
    let snippet: String = redacted.chars().take(12_000).collect();
    format!(
        "Based on this git diff, output ONLY a JSON object with keys \"commit\" (conventional commit subject line <= 72 chars) and \"pr_title\" (concise PR title <= 80 chars):\n\n{snippet}"
    )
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
    let mut cmd = Command::new("gh");
    cnx_protocol::process::hide_tokio_console_window(&mut cmd);
    cmd.args(&args).current_dir(workspace);
    let (status, stdout, stderr) = run_command_bounded(
        &mut cmd,
        None,
        Duration::from_secs(30),
        128 * 1024,
        GIT_STDERR_LIMIT,
        "gh pr create timed out",
    )
    .await
    .context("Failed to execute `gh` CLI (ensure GitHub CLI is installed)")?;
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr.bytes).trim().to_string();
        bail!("`gh pr create` failed: {stderr}");
    }
    Ok(String::from_utf8_lossy(&stdout.bytes).trim().to_string())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitIdentityConfig {
    pub local_name: String,
    pub local_email: String,
    pub global_name: String,
    pub global_email: String,
    pub effective_name: String,
    pub effective_email: String,
    pub gpg_sign: bool,
    pub gpg_format: String,
    pub signing_key: String,
}

pub fn parse_git_config_show_scope_null(raw: &[u8]) -> GitIdentityConfig {
    let mut cfg = GitIdentityConfig::default();
    let mut parts = raw.split(|&b| b == 0).peekable();
    while let Some(scope_bytes) = parts.next() {
        if scope_bytes.is_empty() {
            continue;
        }
        let scope = String::from_utf8_lossy(scope_bytes);
        let scope_trimmed = scope.trim();
        let entry_s = if let Some((sc, rest)) = scope_trimmed.split_once('\t') {
            let (key, val) = match rest.split_once('\n') {
                Some((k, v)) => (k.trim(), v.trim()),
                None => (rest.trim(), ""),
            };
            apply_git_identity_kv(&mut cfg, sc.trim(), key, val);
            continue;
        } else if let Some(entry_bytes) = parts.next() {
            String::from_utf8_lossy(entry_bytes)
        } else {
            break;
        };
        let (key, val) = match entry_s.split_once('\n') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => (entry_s.trim(), ""),
        };
        apply_git_identity_kv(&mut cfg, scope_trimmed, key, val);
    }
    cfg
}

fn apply_git_identity_kv(cfg: &mut GitIdentityConfig, scope: &str, key: &str, val: &str) {
    if key.eq_ignore_ascii_case("user.name") {
        let v = val.to_string();
        match scope {
            "local" | "worktree" => cfg.local_name = v.clone(),
            "global" => cfg.global_name = v.clone(),
            _ => {}
        }
        cfg.effective_name = v;
    } else if key.eq_ignore_ascii_case("user.email") {
        let v = val.to_string();
        match scope {
            "local" | "worktree" => cfg.local_email = v.clone(),
            "global" => cfg.global_email = v.clone(),
            _ => {}
        }
        cfg.effective_email = v;
    } else if key.eq_ignore_ascii_case("commit.gpgsign") {
        cfg.gpg_sign = val.eq_ignore_ascii_case("true") || val == "1";
    } else if key.eq_ignore_ascii_case("gpg.format") {
        cfg.gpg_format = val.to_string();
    } else if key.eq_ignore_ascii_case("user.signingkey") {
        cfg.signing_key = val.to_string();
    }
}

pub async fn read_git_identity_config(workspace: &Path) -> GitIdentityConfig {
    match git(workspace, &["config", "--list", "--show-scope", "--null"]).await {
        Ok(bytes) => parse_git_config_show_scope_null(&bytes),
        Err(_) => GitIdentityConfig::default(),
    }
}

pub async fn set_local_git_identity(
    workspace: &Path,
    name: &str,
    email: &str,
    gpg_sign: Option<bool>,
) -> Result<()> {
    let clean_name = name.trim();
    let clean_email = email.trim();
    anyhow::ensure!(!clean_name.starts_with('-'), "Invalid git user.name");
    anyhow::ensure!(!clean_email.starts_with('-'), "Invalid git user.email");
    if !clean_name.is_empty() {
        git(workspace, &["config", "--local", "user.name", clean_name]).await?;
    }
    if !clean_email.is_empty() {
        git(workspace, &["config", "--local", "user.email", clean_email]).await?;
    }
    if let Some(sign) = gpg_sign {
        git(
            workspace,
            &[
                "config",
                "--local",
                "commit.gpgsign",
                if sign { "true" } else { "false" },
            ],
        )
        .await?;
    }
    Ok(())
}

pub fn commit_sig_badge(sig_status: &str) -> Option<&'static str> {
    match sig_status.trim() {
        "G" => Some("✓"),
        "B" => Some("✗"),
        "U" | "X" | "Y" | "E" => Some("~"),
        _ => None,
    }
}

pub fn is_protected_default_branch(branch: &str) -> bool {
    let clean = branch.trim().to_ascii_lowercase();
    clean.is_empty()
        || clean == "head"
        || matches!(
            clean.as_str(),
            "main" | "master" | "production" | "prod" | "release"
        )
}

pub async fn push_force_with_lease(workspace: &Path) -> Result<String> {
    let raw = git(workspace, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
    let branch = String::from_utf8_lossy(&raw).trim().to_string();
    anyhow::ensure!(
        !is_protected_default_branch(&branch),
        "Refused --force-with-lease on protected branch `{branch}`"
    );
    let clean_branch = validate_git_ref_arg(&branch)?;
    let bytes = git(
        workspace,
        &["push", "--force-with-lease", "origin", clean_branch],
    )
    .await?;
    let out = String::from_utf8_lossy(&bytes).trim().to_string();
    Ok(if out.is_empty() {
        format!("Force-pushed `{clean_branch}` with lease")
    } else {
        out
    })
}

pub async fn stash_push_single_file(
    workspace: &Path,
    rel_path: &str,
    message: &str,
) -> Result<String> {
    let clean_rel = workspace_relative_path(workspace, rel_path)
        .ok_or_else(|| anyhow::anyhow!("Invalid workspace relative path"))?;
    anyhow::ensure!(!clean_rel.starts_with('-'), "Invalid path");
    let msg = if message.trim().is_empty() {
        format!("stash {clean_rel}")
    } else {
        message.trim().to_string()
    };
    let bytes = git(
        workspace,
        &["stash", "push", "-u", "-m", &msg, "--", &clean_rel],
    )
    .await?;
    let out = String::from_utf8_lossy(&bytes).trim().to_string();
    Ok(if out.is_empty() {
        format!("Stashed `{clean_rel}`")
    } else {
        out
    })
}

pub async fn stash_apply(workspace: &Path, reference: &str) -> Result<String> {
    let trimmed = reference.trim();
    let args: Vec<&str> = if trimmed.is_empty() {
        vec!["stash", "apply"]
    } else if trimmed
        .strip_prefix("stash@{")
        .and_then(|rest| rest.strip_suffix('}'))
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
    {
        vec!["stash", "apply", trimmed]
    } else {
        let r = validate_git_ref_arg(reference)?;
        vec!["stash", "apply", r]
    };
    let bytes = git(workspace, &args).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectGitStatusSummary {
    pub path: std::path::PathBuf,
    pub name: String,
    pub branch: String,
    pub dirty_count: usize,
    pub ahead: usize,
    pub behind: usize,
    pub is_git_repo: bool,
}

fn parse_porcelain_branch_counts(header: &str) -> (String, usize, usize) {
    let trimmed = header.trim().strip_prefix("## ").unwrap_or(header).trim();
    let branch_part = trimmed.split("...").next().unwrap_or(trimmed).trim();
    let branch = branch_part
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();
    let mut ahead = 0usize;
    let mut behind = 0usize;
    if let (Some(l), Some(r)) = (trimmed.rfind('['), trimmed.rfind(']')) {
        if r > l {
            for seg in trimmed[l + 1..r].split(',') {
                let s = seg.trim();
                if let Some(rest) = s.strip_prefix("ahead ") {
                    ahead = rest.trim().parse().unwrap_or(0);
                } else if let Some(rest) = s.strip_prefix("behind ") {
                    behind = rest.trim().parse().unwrap_or(0);
                }
            }
        }
    }
    (branch, ahead, behind)
}

pub async fn collect_projects_git_status(
    paths: Vec<std::path::PathBuf>,
) -> Vec<ProjectGitStatusSummary> {
    let mut seen = std::collections::HashSet::new();
    let mut targets = Vec::new();
    for p in paths {
        if targets.len() >= 16 || !p.is_dir() || !seen.insert(p.clone()) {
            continue;
        }
        targets.push((targets.len(), p));
    }
    if targets.is_empty() {
        return Vec::new();
    }

    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(8));
    let mut join_set = tokio::task::JoinSet::new();
    for (idx, p) in targets {
        let sem = std::sync::Arc::clone(&sem);
        join_set.spawn(async move {
            let _permit = sem.acquire_owned().await.ok();
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("project")
                .to_string();
            let summary = match git(&p, &["status", "--porcelain=v1", "-b"]).await {
                Ok(bytes) => {
                    let txt = String::from_utf8_lossy(&bytes);
                    let mut lines = txt.lines();
                    let (branch, ahead, behind) = lines
                        .next()
                        .map(parse_porcelain_branch_counts)
                        .unwrap_or_default();
                    let dirty_count = lines.filter(|l| !l.trim().is_empty()).count();
                    ProjectGitStatusSummary {
                        path: p,
                        name,
                        branch,
                        dirty_count,
                        ahead,
                        behind,
                        is_git_repo: true,
                    }
                }
                Err(_) => ProjectGitStatusSummary {
                    path: p,
                    name,
                    is_git_repo: false,
                    ..Default::default()
                },
            };
            (idx, summary)
        });
    }

    let mut indexed = Vec::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok(item) = res {
            indexed.push(item);
        }
    }
    indexed.sort_by_key(|(idx, _)| *idx);
    indexed.into_iter().map(|(_, s)| s).collect()
}

pub async fn commit_fixup_staged(workspace: &Path, target_hash: &str) -> Result<String> {
    let target = target_hash.trim();
    anyhow::ensure!(is_safe_git_ref(target), "Invalid fixup target commit");
    let fixup_arg = format!("--fixup={target}");
    let out = git(workspace, &["commit", &fixup_arg]).await?;
    let summary = String::from_utf8_lossy(&out).trim().to_string();
    Ok(if summary.is_empty() {
        format!("Created fixup commit for {target}")
    } else {
        summary
    })
}

pub async fn rebase_autosquash(workspace: &Path, base_ref: &str) -> Result<String> {
    let base = base_ref.trim();
    anyhow::ensure!(is_safe_git_ref(base), "Invalid rebase base ref");
    let mut cmd = Command::new("git");
    cnx_protocol::process::hide_tokio_console_window(&mut cmd);
    cmd.args([
        "--no-pager",
        "-c",
        "color.ui=false",
        "rebase",
        "-i",
        "--autosquash",
        "--autostash",
        base,
    ])
    .current_dir(workspace)
    .env("GIT_OPTIONAL_LOCKS", "0")
    .env("GIT_SEQUENCE_EDITOR", "true")
    .env("GIT_EDITOR", "true");
    let (status, stdout, stderr) = run_command_bounded(
        &mut cmd,
        None,
        Duration::from_secs(60),
        256 * 1024,
        GIT_STDERR_LIMIT,
        "git rebase --autosquash timed out",
    )
    .await
    .context("Failed to execute git rebase --autosquash")?;
    if !status.success() {
        let err = String::from_utf8_lossy(&stderr.bytes).trim().to_string();
        let msg = if err.is_empty() {
            String::from_utf8_lossy(&stdout.bytes).trim().to_string()
        } else {
            err
        };
        bail!("Autosquash rebase failed ({msg}). Run `git rebase --abort` if conflicts remain.");
    }
    let ok_msg = String::from_utf8_lossy(&stdout.bytes).trim().to_string();
    Ok(if ok_msg.is_empty() {
        format!("Autosquash rebase onto {base} completed")
    } else {
        ok_msg
    })
}

pub async fn restore_file_from_ref(
    workspace: &Path,
    git_ref: &str,
    rel_path: &str,
) -> Result<String> {
    let r = git_ref.trim();
    anyhow::ensure!(is_safe_git_ref(r), "Invalid git ref");
    let clean_rel =
        workspace_relative_path(workspace, rel_path).context("Invalid workspace file path")?;
    let src_arg = format!("--source={r}");
    if git(workspace, &["restore", &src_arg, "--", &clean_rel])
        .await
        .is_err()
    {
        git(workspace, &["checkout", r, "--", &clean_rel]).await?;
    }
    Ok(format!("Restored {clean_rel} from {r}"))
}
