//! Local repository `.git/hooks/pre-commit` wizard for secret leak scanning and custom checks.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

pub const MANAGED_HOOK_MARKER: &str = "# CODEX-NATIVE-MANAGED-PRE-COMMIT";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalGitHookStatus {
    pub is_git_repo: bool,
    pub pre_commit_installed: bool,
    pub pre_commit_managed: bool,
    pub hook_path: Option<PathBuf>,
}

fn resolve_hooks_dir(workspace: &Path) -> Option<PathBuf> {
    let git_entry = workspace.join(".git");
    if git_entry.is_dir() {
        Some(git_entry.join("hooks"))
    } else if git_entry.is_file() {
        // Worktree `.git` file pointing to `gitdir: ...`
        let raw = std::fs::read_to_string(&git_entry).ok()?;
        let line = raw.lines().find(|l| l.trim_start().starts_with("gitdir:"))?;
        let target = line.trim_start().strip_prefix("gitdir:")?.trim();
        let p = Path::new(target);
        let abs = if p.is_absolute() {
            p.to_path_buf()
        } else {
            workspace.join(p)
        };
        Some(abs.join("hooks"))
    } else {
        None
    }
}

pub fn inspect_git_hooks(workspace: &Path) -> LocalGitHookStatus {
    let Some(hooks_dir) = resolve_hooks_dir(workspace) else {
        return LocalGitHookStatus::default();
    };
    let pre_commit = hooks_dir.join("pre-commit");
    if !pre_commit.is_file() {
        return LocalGitHookStatus {
            is_git_repo: true,
            pre_commit_installed: false,
            pre_commit_managed: false,
            hook_path: Some(pre_commit),
        };
    }
    let managed = std::fs::read_to_string(&pre_commit)
        .map(|s| s.contains(MANAGED_HOOK_MARKER))
        .unwrap_or(false);
    LocalGitHookStatus {
        is_git_repo: true,
        pre_commit_installed: true,
        pre_commit_managed: managed,
        hook_path: Some(pre_commit),
    }
}

pub fn render_pre_commit_script(check_secrets: bool, custom_cmd: &str) -> String {
    let mut script = format!(
        "#!/bin/sh\n{MANAGED_HOOK_MARKER}\nset -e\n\n"
    );
    if check_secrets {
        script.push_str(
            "# Scan staged diff additions for accidental credentials or private keys\n\
             if git diff --cached --unified=0 | grep -nE '^\\+.*(ghp_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9_\\-]{20,}|BEGIN (RSA|OPENSSH|EC) PRIVATE KEY)' >/dev/null; then\n  \
               echo '[codex-native pre-commit] Blocked commit: potential secret or private key detected in staged changes.' >&2\n  \
               exit 1\n\
             fi\n\n",
        );
    }
    let trimmed = custom_cmd.trim();
    if !trimmed.is_empty() {
        script.push_str(&format!(
            "# Custom verification command\n{trimmed}\n"
        ));
    }
    script
}

pub fn install_pre_commit_hook(
    workspace: &Path,
    check_secrets: bool,
    custom_cmd: &str,
) -> Result<PathBuf> {
    let hooks_dir = resolve_hooks_dir(workspace)
        .ok_or_else(|| anyhow::anyhow!("Not a Git repository: {}", workspace.display()))?;
    std::fs::create_dir_all(&hooks_dir)?;
    let hook_path = hooks_dir.join("pre-commit");
    if hook_path.exists() {
        let existing = std::fs::read_to_string(&hook_path).unwrap_or_default();
        if !existing.trim().is_empty() && !existing.contains(MANAGED_HOOK_MARKER) {
            bail!(
                "Refusing to overwrite existing unmanaged hook at {}",
                hook_path.display()
            );
        }
    }
    let content = render_pre_commit_script(check_secrets, custom_cmd);
    std::fs::write(&hook_path, content)
        .with_context(|| format!("Failed to write {}", hook_path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut perms = std::fs::metadata(&hook_path)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms)?;
    }
    Ok(hook_path)
}

pub fn uninstall_pre_commit_hook(workspace: &Path) -> Result<bool> {
    let Some(hooks_dir) = resolve_hooks_dir(workspace) else {
        return Ok(false);
    };
    let hook_path = hooks_dir.join("pre-commit");
    if !hook_path.is_file() {
        return Ok(false);
    }
    let existing = std::fs::read_to_string(&hook_path).unwrap_or_default();
    if !existing.contains(MANAGED_HOOK_MARKER) {
        bail!(
            "Existing hook at {} is not managed by codex-native",
            hook_path.display()
        );
    }
    std::fs::remove_file(&hook_path)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_inspects_and_uninstalls_managed_pre_commit_hook() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".git/hooks")).unwrap();

        let status0 = inspect_git_hooks(dir.path());
        assert!(status0.is_git_repo);
        assert!(!status0.pre_commit_installed);

        let path = install_pre_commit_hook(dir.path(), true, "cargo check").unwrap();
        assert!(path.is_file());
        let status1 = inspect_git_hooks(dir.path());
        assert!(status1.pre_commit_installed && status1.pre_commit_managed);
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(body.contains("cargo check") && body.contains("github_pat_"));

        assert!(uninstall_pre_commit_hook(dir.path()).unwrap());
        assert!(!inspect_git_hooks(dir.path()).pre_commit_installed);

        // Refuses overwriting unmanaged custom hook
        std::fs::write(dir.path().join(".git/hooks/pre-commit"), "#!/bin/sh\necho custom\n").unwrap();
        assert!(install_pre_commit_hook(dir.path(), true, "").is_err());
    }
}
