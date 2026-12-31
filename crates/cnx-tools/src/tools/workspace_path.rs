use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

pub struct WorkspacePath {
    root: PathBuf,
}

impl WorkspacePath {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn existing(&self, raw_path: &str) -> Result<PathBuf> {
        let root = self.root()?;
        let candidate = Self::candidate(&root, raw_path)?;
        let resolved = fs::canonicalize(&candidate)
            .with_context(|| format!("Path is unavailable: {}", candidate.display()))?;
        Self::ensure_inside(&root, resolved)
    }

    pub fn for_write(&self, raw_path: &str) -> Result<PathBuf> {
        let root = self.root()?;
        let candidate = Self::candidate(&root, raw_path)?;
        let mut probe = candidate.clone();
        let mut missing = Vec::<OsString>::new();

        loop {
            match fs::symlink_metadata(&probe) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        bail!("Path contains a symlink: {}", probe.display());
                    }
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let Some(name) = probe.file_name() else {
                        bail!("Path cannot be resolved inside the workspace: {raw_path}");
                    };
                    missing.push(name.to_os_string());
                    probe.pop();
                }
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("Path is unavailable: {}", probe.display()));
                }
            }
        }

        let mut resolved = Self::ensure_inside(
            &root,
            fs::canonicalize(&probe)
                .with_context(|| format!("Path is unavailable: {}", probe.display()))?,
        )?;
        for component in missing.iter().rev() {
            resolved.push(component);
        }
        Ok(resolved)
    }

    pub fn root(&self) -> Result<PathBuf> {
        let root = fs::canonicalize(&self.root).context("Workspace directory is unavailable")?;
        if !root.is_dir() {
            bail!("Workspace path is not a directory: {}", root.display());
        }
        Ok(root)
    }

    fn candidate(root: &Path, raw_path: &str) -> Result<PathBuf> {
        if raw_path.trim().is_empty() {
            bail!("Path must not be empty");
        }
        let path = Path::new(raw_path);
        Ok(if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        })
    }

    fn ensure_inside(root: &Path, path: PathBuf) -> Result<PathBuf> {
        if canonical_path_is_inside(root, &path) {
            Ok(path)
        } else {
            bail!(
                "Path escapes the workspace: {}\nWorkspace boundary blocked this path; do not retry the same path or bypass the boundary with shell tools. Tell the user the file belongs to another project and suggest switching to that project.",
                display_path_for_error(&path)
            );
        }
    }
}

/// `std::fs::canonicalize` on Windows prefixes local paths with `\\?\` and UNC
/// paths with `\\?\UNC\`. `Path::starts_with` treats that prefix as a different
/// component from the same path without it, and it is case-sensitive, so a
/// file inside the workspace was reported as an escape.
fn strip_windows_verbatim_prefix(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.to_string()
    }
}

fn windows_style_path(raw: &str) -> bool {
    let stripped = strip_windows_verbatim_prefix(raw);
    let bytes = stripped.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        || stripped.starts_with(r"\\")
}

/// Component list for a Windows path. `None` when the path still contains
/// `..` — callers must canonicalize before this check.
fn windows_path_components(raw: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    for part in strip_windows_verbatim_prefix(raw).split(['\\', '/']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        parts.push(part.to_lowercase());
    }
    Some(parts)
}

fn canonical_path_is_inside(root: &Path, path: &Path) -> bool {
    let root_raw = root.to_string_lossy();
    let path_raw = path.to_string_lossy();
    if windows_style_path(&root_raw) || windows_style_path(&path_raw) {
        let (Some(root_parts), Some(path_parts)) = (
            windows_path_components(&root_raw),
            windows_path_components(&path_raw),
        ) else {
            return false;
        };
        return !root_parts.is_empty() && path_parts.starts_with(&root_parts);
    }
    path.starts_with(root)
}

fn display_path_for_error(path: &Path) -> String {
    strip_windows_verbatim_prefix(&path.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::{canonical_path_is_inside, display_path_for_error, WorkspacePath};
    use std::path::Path;

    #[test]
    fn rejects_paths_outside_workspace() {
        let root = tempfile::tempdir().unwrap();
        let workspace = WorkspacePath::new(root.path());
        assert!(workspace.existing("../outside").is_err());
        assert!(workspace.for_write("../outside/new.txt").is_err());
    }

    #[test]
    fn resolves_new_files_without_leaving_workspace() {
        let root = tempfile::tempdir().unwrap();
        let workspace = WorkspacePath::new(root.path());
        let path = workspace.for_write("nested/new.txt").unwrap();
        assert!(path.starts_with(workspace.root().unwrap()));
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("new.txt")
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_write_targets() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let link = root.path().join("linked");
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        let workspace = WorkspacePath::new(root.path());

        assert!(workspace.for_write("linked/new.txt").is_err());
    }

    #[test]
    fn windows_verbatim_prefix_and_drive_case_do_not_false_reject() {
        let root = Path::new(r"C:\Users\27852\Desktop\xigu-fa-交接");
        let file = Path::new(r"\\?\C:\Users\27852\Desktop\xigu-fa-交接\开新会话.md");
        assert!(
            canonical_path_is_inside(root, file),
            "verbatim child of a non-verbatim root is still inside"
        );
        assert!(canonical_path_is_inside(
            Path::new(r"\\?\C:\Work"),
            Path::new(r"c:\work\File.md"),
        ));
        assert!(canonical_path_is_inside(
            Path::new(r"\\?\UNC\server\share"),
            Path::new(r"\\server\share\notes\开新会话.md"),
        ));
        assert!(!canonical_path_is_inside(
            Path::new(r"\\?\C:\work"),
            Path::new(r"\\?\C:\work-extra\file.md"),
        ));
        assert!(!canonical_path_is_inside(
            Path::new(r"C:\work"),
            Path::new(r"D:\work\file.md"),
        ));
        assert!(!canonical_path_is_inside(
            Path::new(r"C:\work"),
            Path::new(r"C:\work\..\outside\file.md"),
        ));
        assert_eq!(
            display_path_for_error(file),
            r"C:\Users\27852\Desktop\xigu-fa-交接\开新会话.md"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_canonicalize_verbatim_path_stays_inside_workspace() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("开新会话.md");
        std::fs::write(&file, "handoff").unwrap();
        let workspace = WorkspacePath::new(root.path());
        let canonical = std::fs::canonicalize(&file).unwrap();
        let rendered = canonical.to_string_lossy();
        assert!(
            rendered.starts_with(r"\\?\"),
            "expected a verbatim canonical path, got {rendered}"
        );
        let resolved = workspace
            .existing(canonical.to_str().expect("utf-8 path"))
            .expect("verbatim path inside the workspace");
        assert!(canonical_path_is_inside(
            &workspace.root().unwrap(),
            &resolved
        ));

        let stripped = rendered.trim_start_matches(r"\\?\");
        assert!(workspace.existing(stripped).is_ok());

        let mut flipped = stripped.to_string();
        let first = flipped.chars().next().unwrap();
        let replacement = if first.is_ascii_uppercase() {
            first.to_ascii_lowercase().to_string()
        } else {
            first.to_ascii_uppercase().to_string()
        };
        flipped.replace_range(..first.len_utf8(), &replacement);
        assert!(
            workspace.existing(&flipped).is_ok(),
            "drive-letter case still inside: {flipped}"
        );

        let outside_dir = tempfile::tempdir().unwrap();
        let outside = outside_dir.path().join("开新会话.md");
        std::fs::write(&outside, "nope").unwrap();
        let outside_canon = std::fs::canonicalize(&outside).unwrap();
        let error = workspace
            .existing(&outside_canon.to_string_lossy())
            .unwrap_err()
            .to_string();
        assert!(error.contains("escapes the workspace"), "{error}");
        assert!(
            !error.contains(r"\\?\"),
            "error should not lead with the verbatim prefix: {error}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_broken_symlinks_without_creating_their_targets() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let destination = outside.path().join("missing");
        std::os::unix::fs::symlink(&destination, root.path().join("broken")).unwrap();
        let workspace = WorkspacePath::new(root.path());
        assert!(workspace.for_write("broken").is_err());
        assert!(workspace.for_write("broken/new.txt").is_err());
        assert!(!destination.exists());
    }
}
