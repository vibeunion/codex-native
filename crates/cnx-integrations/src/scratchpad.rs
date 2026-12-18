//! Zero-Git Scratchpad Workspace (`~/.codex-native/scratchpad`) & One-Click Git Promotion.
//!
//! Allows users to immediately prototype apps, scripts, reports, and data pipelines without
//! creating or binding a Git repository first, and later promote the scratchpad (or a subfolder)
//! into an initialized Git repository with one click.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn default_scratchpad_dir() -> PathBuf {
    let base = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(".codex-native").join("scratchpad")
}

pub fn ensure_default_scratchpad_workspace() -> Result<PathBuf> {
    ensure_scratchpad_workspace_at(&default_scratchpad_dir())
}

pub fn ensure_scratchpad_workspace_at(dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("Failed to create scratchpad workspace {}", dir.display()))?;
    let readme = dir.join("README.md");
    if !readme.exists() {
        let _ = std::fs::write(
            &readme,
            "# Scratchpad Workspace\n\n\
             Lightweight zero-Git workspace for quick scripts, interactive prototypes, and notes.\n\
             You can promote this folder to a full Git repository anytime from the workspace header.\n",
        );
    }
    Ok(dir.to_path_buf())
}

pub fn is_scratchpad_workspace(dir: &Path) -> bool {
    let def = default_scratchpad_dir();
    let canon_dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let canon_def = std::fs::canonicalize(&def).unwrap_or(def);
    canon_dir == canon_def || (!dir.join(".git").exists() && canon_dir.starts_with(&canon_def))
}

/// Promotes an existing scratchpad directory (either in-place or copied into `destination`)
/// into a real Git repository with a clean initial commit.
pub fn promote_scratchpad_to_git_project(
    source_dir: &Path,
    destination_override: Option<&Path>,
) -> Result<PathBuf> {
    if !source_dir.is_dir() {
        bail!(
            "Scratchpad directory does not exist: {}",
            source_dir.display()
        );
    }
    let target = match destination_override {
        Some(dst) if dst != source_dir => {
            std::fs::create_dir_all(dst)?;
            copy_dir_filtered(source_dir, dst, 0)?;
            dst.to_path_buf()
        }
        _ => source_dir.to_path_buf(),
    };

    if !target.join(".git").exists() {
        let mut init_cmd = Command::new("git");
        cnx_protocol::process::hide_std_console_window(&mut init_cmd);
        let status = init_cmd
            .arg("init")
            .current_dir(&target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("Failed executing `git init` for scratchpad promotion")?;
        anyhow::ensure!(
            status.success(),
            "`git init` failed in {}",
            target.display()
        );
    }

    if !target.join(".gitignore").exists() {
        let _ = std::fs::write(
            target.join(".gitignore"),
            ".env\n.env.*\n!.env.example\nnode_modules/\ntarget/\n.DS_Store\n",
        );
    }

    let mut add_cmd = Command::new("git");
    cnx_protocol::process::hide_std_console_window(&mut add_cmd);
    let _ = add_cmd
        .args(["add", "."])
        .current_dir(&target)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    let mut commit_cmd = Command::new("git");
    cnx_protocol::process::hide_std_console_window(&mut commit_cmd);
    let _ = commit_cmd
        .args([
            "-c",
            "user.name=Codex Native",
            "-c",
            "user.email=codex-native@local",
            "commit",
            "-m",
            "chore: promote scratchpad workspace to git project",
        ])
        .current_dir(&target)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    Ok(target)
}

fn copy_dir_filtered(src: &Path, dst: &Path, depth: usize) -> Result<()> {
    if depth > 8 {
        return Ok(());
    }
    for entry in std::fs::read_dir(src)?.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            ".git" | "node_modules" | "target" | ".DS_Store"
        ) {
            continue;
        }
        let meta = std::fs::symlink_metadata(entry.path())?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let dst_path = dst.join(&name);
        if meta.is_dir() {
            std::fs::create_dir_all(&dst_path)?;
            copy_dir_filtered(&entry.path(), &dst_path, depth + 1)?;
        } else if meta.is_file() {
            std::fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratchpad_initializes_without_git_and_promotes_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let pad = tmp.path().join("scratch");
        ensure_scratchpad_workspace_at(&pad).unwrap();
        assert!(pad.join("README.md").is_file());
        assert!(!pad.join(".git").exists());

        std::fs::write(pad.join("demo.html"), "<h1>Prototype</h1>").unwrap();
        std::fs::write(pad.join(".env"), "API_SECRET=do-not-commit").unwrap();

        let promoted_dir = tmp.path().join("promoted-repo");
        promote_scratchpad_to_git_project(&pad, Some(&promoted_dir)).unwrap();
        assert!(promoted_dir.join(".git").exists());
        assert!(promoted_dir.join("demo.html").is_file());
        assert!(promoted_dir.join(".gitignore").is_file());
    }
}
