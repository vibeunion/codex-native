use std::collections::HashSet;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTreeRow {
    pub name: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub depth: usize,
    pub expanded: bool,
}

const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", ".next", "dist", "build"];

pub fn build_visible_file_tree(
    workspace: &Path,
    expanded_dirs: &HashSet<String>,
    max_rows: usize,
) -> Vec<FileTreeRow> {
    let mut rows = Vec::new();
    collect_dir(workspace, "", 0, expanded_dirs, max_rows, &mut rows);
    rows
}

fn collect_dir(
    root: &Path,
    rel_dir: &str,
    depth: usize,
    expanded_dirs: &HashSet<String>,
    max_rows: usize,
    out: &mut Vec<FileTreeRow>,
) {
    if out.len() >= max_rows || depth > 8 {
        return;
    }
    let dir_path = if rel_dir.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel_dir)
    };
    let Ok(rd) = std::fs::read_dir(&dir_path) else {
        return;
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name != ".codex" && name != ".github" {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let is_dir = meta.is_dir();
        if is_dir && SKIP_DIRS.contains(&name.as_str()) {
            continue;
        }
        if is_dir {
            dirs.push(name);
        } else {
            files.push(name);
        }
    }
    dirs.sort_by_key(|a| a.to_lowercase());
    files.sort_by_key(|a| a.to_lowercase());

    for name in dirs {
        if out.len() >= max_rows {
            return;
        }
        let rel = if rel_dir.is_empty() {
            name.clone()
        } else {
            format!("{rel_dir}/{name}")
        };
        let expanded = expanded_dirs.contains(&rel);
        out.push(FileTreeRow {
            name,
            rel_path: rel.clone(),
            is_dir: true,
            depth,
            expanded,
        });
        if expanded {
            collect_dir(root, &rel, depth + 1, expanded_dirs, max_rows, out);
        }
    }

    for name in files {
        if out.len() >= max_rows {
            return;
        }
        let rel = if rel_dir.is_empty() {
            name.clone()
        } else {
            format!("{rel_dir}/{name}")
        };
        out.push(FileTreeRow {
            name,
            rel_path: rel,
            is_dir: false,
            depth,
            expanded: false,
        });
    }
}

pub fn read_preview_file(workspace: &Path, rel_path: &str, max_bytes: usize) -> anyhow::Result<String> {
    let clean = rel_path.trim().trim_start_matches('/');
    anyhow::ensure!(
        !clean.is_empty() && !clean.contains(".."),
        "Invalid workspace file path"
    );
    let full = workspace.join(clean);
    let root = std::fs::canonicalize(workspace)?;
    let canon = std::fs::canonicalize(&full)?;
    anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
    let bytes = std::fs::read(&canon)?;
    let slice = if bytes.len() > max_bytes {
        &bytes[..max_bytes]
    } else {
        &bytes[..]
    };
    Ok(String::from_utf8_lossy(slice).into_owned())
}

pub fn format_line_range_snippet(
    rel_path: &str,
    content: &str,
    start_line: usize,
    end_line: usize,
) -> String {
    let lo = start_line.min(end_line).max(1);
    let hi = start_line.max(end_line).max(1);
    let selected: Vec<String> = content
        .lines()
        .enumerate()
        .filter_map(|(idx, line)| {
            let ln = idx + 1;
            if ln >= lo && ln <= hi {
                Some(format!("{ln:>4}: {line}"))
            } else {
                None
            }
        })
        .collect();
    format!("`{rel_path}:L{lo}-L{hi}`\n```\n{}\n```", selected.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_file_tree_previews_and_formats_snippet() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::create_dir_all(dir.path().join("target")).unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "pub fn one() {}\npub fn two() {}\npub fn three() {}\n").unwrap();
        std::fs::write(dir.path().join("target/ignored.txt"), "skip").unwrap();

        let mut expanded = HashSet::new();
        let collapsed = build_visible_file_tree(dir.path(), &expanded, 100);
        assert!(collapsed.iter().any(|r| r.rel_path == "src" && r.is_dir));
        assert!(!collapsed.iter().any(|r| r.rel_path == "target"));
        assert!(!collapsed.iter().any(|r| r.rel_path == "src/lib.rs"));

        expanded.insert("src".into());
        let open = build_visible_file_tree(dir.path(), &expanded, 100);
        assert!(open.iter().any(|r| r.rel_path == "src/lib.rs" && r.depth == 1));

        let content = read_preview_file(dir.path(), "src/lib.rs", 8192).unwrap();
        let snippet = format_line_range_snippet("src/lib.rs", &content, 1, 2);
        assert!(snippet.contains("src/lib.rs:L1-L2"));
        assert!(snippet.contains("pub fn two()"));
    }
}
