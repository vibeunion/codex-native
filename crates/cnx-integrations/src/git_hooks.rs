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

fn read_bounded_non_symlink(path: &Path, max_bytes: usize) -> Option<String> {
    use std::io::Read as _;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > max_bytes as u64 {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
    (&mut file)
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn resolve_hooks_dir(workspace: &Path) -> Option<PathBuf> {
    let git_entry = workspace.join(".git");
    let meta = std::fs::symlink_metadata(&git_entry).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    if meta.is_dir() {
        Some(git_entry.join("hooks"))
    } else if meta.is_file() {
        // Worktree `.git` file pointing to `gitdir: ...`
        let raw = read_bounded_non_symlink(&git_entry, 16 * 1024)?;
        let line = raw
            .lines()
            .find(|l| l.trim_start().starts_with("gitdir:"))?;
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
    if std::fs::symlink_metadata(&hooks_dir)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return LocalGitHookStatus::default();
    }
    let pre_commit = hooks_dir.join("pre-commit");
    let Ok(meta) = std::fs::symlink_metadata(&pre_commit) else {
        return LocalGitHookStatus {
            is_git_repo: true,
            pre_commit_installed: false,
            pre_commit_managed: false,
            hook_path: Some(pre_commit),
        };
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return LocalGitHookStatus {
            is_git_repo: true,
            pre_commit_installed: false,
            pre_commit_managed: false,
            hook_path: Some(pre_commit),
        };
    }
    let managed = read_bounded_non_symlink(&pre_commit, 256 * 1024)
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
    let mut script = format!("#!/bin/sh\n{MANAGED_HOOK_MARKER}\nset -e\n\n");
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
        script.push_str(&format!("# Custom verification command\n{trimmed}\n"));
    }
    script
}

pub fn install_pre_commit_hook(
    workspace: &Path,
    check_secrets: bool,
    custom_cmd: &str,
) -> Result<PathBuf> {
    use std::io::Write as _;
    let hooks_dir = resolve_hooks_dir(workspace)
        .ok_or_else(|| anyhow::anyhow!("Not a Git repository: {}", workspace.display()))?;
    std::fs::create_dir_all(&hooks_dir)?;
    anyhow::ensure!(
        !std::fs::symlink_metadata(&hooks_dir)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false),
        "Refusing to write into symlinked hooks dir {}",
        hooks_dir.display()
    );
    let hook_path = hooks_dir.join("pre-commit");
    if let Ok(meta) = std::fs::symlink_metadata(&hook_path) {
        anyhow::ensure!(
            !meta.file_type().is_symlink(),
            "Refusing to overwrite symlinked hook {}",
            hook_path.display()
        );
        let existing = read_bounded_non_symlink(&hook_path, 256 * 1024).unwrap_or_default();
        if !existing.trim().is_empty() && !existing.contains(MANAGED_HOOK_MARKER) {
            bail!(
                "Refusing to overwrite existing unmanaged hook at {}",
                hook_path.display()
            );
        }
    }
    let content = render_pre_commit_script(check_secrets, custom_cmd);
    let nonce: u64 = rand::random();
    let stage = hooks_dir.join(format!(
        ".pre-commit.tmp-{}-{nonce:016x}",
        std::process::id()
    ));
    let write_res = (|| -> Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&stage)?;
        f.write_all(content.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mut perms = f.metadata()?.permissions();
            perms.set_mode(0o755);
            f.set_permissions(perms)?;
        }
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&stage);
        return Err(err);
    }
    std::fs::rename(&stage, &hook_path)
        .with_context(|| format!("Failed to write {}", hook_path.display()))?;
    Ok(hook_path)
}

pub fn uninstall_pre_commit_hook(workspace: &Path) -> Result<bool> {
    let Some(hooks_dir) = resolve_hooks_dir(workspace) else {
        return Ok(false);
    };
    if std::fs::symlink_metadata(&hooks_dir)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Ok(false);
    }
    let hook_path = hooks_dir.join("pre-commit");
    let Ok(meta) = std::fs::symlink_metadata(&hook_path) else {
        return Ok(false);
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(false);
    }
    let existing = read_bounded_non_symlink(&hook_path, 256 * 1024).unwrap_or_default();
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
        std::fs::write(
            dir.path().join(".git/hooks/pre-commit"),
            "#!/bin/sh\necho custom\n",
        )
        .unwrap();
        assert!(install_pre_commit_hook(dir.path(), true, "").is_err());
    }
}
