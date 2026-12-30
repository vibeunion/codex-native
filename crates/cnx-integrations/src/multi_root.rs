use std::path::PathBuf;
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiRootRepoStatus {
    pub name: String,
    pub root: PathBuf,
    pub branch: String,
    pub changed_files: Vec<String>,
    pub diff_stat: String,
}

fn run_git_multi_root(
    root: &std::path::Path,
    args: &[&str],
    timeout_secs: u64,
) -> Result<crate::worktree::BoundedCmdOutput, String> {
    let mut cmd = Command::new("git");
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.args(args)
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0");
    crate::worktree::run_cmd_bounded(
        &mut cmd,
        &format!("git {}", args.first().copied().unwrap_or("")),
        None,
        std::time::Duration::from_secs(timeout_secs),
        256 * 1024,
        64 * 1024,
    )
    .map_err(|e| e.to_string())
}

pub fn inspect_additional_repos(roots: &[PathBuf]) -> Vec<MultiRootRepoStatus> {
    let mut out = Vec::new();
    for root in roots {
        if !root.exists() {
            continue;
        }
        let name = root
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("repo")
            .to_string();
        let branch = run_git_multi_root(root, &["rev-parse", "--abbrev-ref", "HEAD"], 10)
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "non-git".into());

        let changed_files = run_git_multi_root(root, &["status", "--porcelain"], 10)
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .filter(|line| line.len() >= 4)
                    .map(|line| line[3..].trim().to_string())
                    .collect()
            })
            .unwrap_or_default();

        let diff_stat = run_git_multi_root(root, &["diff", "--shortstat"], 10)
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();

        out.push(MultiRootRepoStatus {
            name,
            root: root.clone(),
            branch,
            changed_files,
            diff_stat,
        });
    }
    out
}

pub fn format_multi_root_context_block(roots: &[PathBuf]) -> String {
    let statuses = inspect_additional_repos(roots);
    if statuses.is_empty() {
        return String::new();
    }
    let mut lines = vec![
        "\n\n[Linked Multi-Root Workspaces — Coordinated repositories available for cross-repo edits]:"
            .to_string(),
    ];
    for st in statuses {
        let dirty = if st.changed_files.is_empty() {
            "clean".into()
        } else {
            format!("{} modified", st.changed_files.len())
        };
        lines.push(format!(
            "- `{}` ({}, branch `{}`, {})",
            st.root.display(),
            st.name,
            st.branch,
            dirty
        ));
    }
    lines.join("\n")
}

pub fn batch_commit_repositories(
    roots: &[PathBuf],
    message: &str,
) -> Vec<(PathBuf, Result<String, String>)> {
    let msg = message.trim();
    let mut results = Vec::new();
    if msg.is_empty() {
        return results;
    }
    for root in roots {
        if !root.exists() {
            results.push((root.clone(), Err("missing directory".into())));
            continue;
        }
        let Ok(st) = run_git_multi_root(root, &["status", "--porcelain"], 10) else {
            results.push((root.clone(), Err("git unavailable".into())));
            continue;
        };
        if !st.status.success() {
            results.push((root.clone(), Err("not a git repository".into())));
            continue;
        }
        if String::from_utf8_lossy(&st.stdout).trim().is_empty() {
            results.push((root.clone(), Ok("clean (skipped)".into())));
            continue;
        }
        let add = run_git_multi_root(root, &["add", "-A"], 30);
        if !matches!(add, Ok(ref o) if o.status.success()) {
            results.push((root.clone(), Err("git add failed".into())));
            continue;
        }
        let commit = run_git_multi_root(
            root,
            &[
                "-c",
                "user.name=codex-native",
                "-c",
                "user.email=codex-native@users.noreply.github.com",
                "commit",
                "-m",
                msg,
            ],
            30,
        );
        match commit {
            Ok(out) if out.status.success() => {
                let first = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .next()
                    .unwrap_or("committed")
                    .to_string();
                results.push((root.clone(), Ok(first)));
            }
            Ok(out) => {
                results.push((
                    root.clone(),
                    Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
                ));
            }
            Err(err) => results.push((root.clone(), Err(err))),
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn init_repo(dir: &Path) {
        Command::new("git")
            .arg("init")
            .current_dir(dir)
            .output()
            .unwrap();
        std::fs::write(dir.join("README.md"), "# repo\n").unwrap();
        Command::new("git")
            .args(["add", "-A"])
            .current_dir(dir)
            .output()
            .unwrap();
        Command::new("git")
            .args([
                "-c",
                "user.name=tester",
                "-c",
                "user.email=tester@example.com",
                "commit",
                "-m",
                "init",
            ])
            .current_dir(dir)
            .output()
            .unwrap();
    }

    #[test]
    fn inspects_and_batch_commits_multiple_repos() {
        let dir = tempfile::tempdir().unwrap();
        let r1 = dir.path().join("frontend");
        let r2 = dir.path().join("backend");
        std::fs::create_dir_all(&r1).unwrap();
        std::fs::create_dir_all(&r2).unwrap();
        init_repo(&r1);
        init_repo(&r2);

        std::fs::write(r2.join("api.rs"), "pub fn ping() {}\n").unwrap();
        let roots = vec![r1.clone(), r2.clone()];

        let inspected = inspect_additional_repos(&roots);
        assert_eq!(inspected.len(), 2);
        assert!(inspected[0].changed_files.is_empty());
        assert_eq!(inspected[1].changed_files, vec!["api.rs".to_string()]);

        let block = format_multi_root_context_block(&roots);
        assert!(block.contains("frontend"));
        assert!(block.contains("1 modified"));

        let committed = batch_commit_repositories(&roots, "feat: sync api");
        assert_eq!(committed.len(), 2);
        assert_eq!(committed[0].1.as_deref(), Ok("clean (skipped)"));
        assert!(committed[1].1.is_ok());
    }
}
