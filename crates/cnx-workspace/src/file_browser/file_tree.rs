use super::git_tree::{cmp_ignore_case, resolve_entry_git_status, FileGitStatus};
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTreeRow {
    pub name: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub depth: usize,
    pub expanded: bool,
    pub git_status: FileGitStatus,
}

const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", ".next", "dist", "build"];

pub fn build_visible_file_tree(
    workspace: &Path,
    expanded_dirs: &HashSet<String>,
    max_rows: usize,
) -> Vec<FileTreeRow> {
    build_visible_file_tree_with_options(workspace, expanded_dirs, false, "", max_rows)
}

pub fn build_visible_file_tree_with_options(
    workspace: &Path,
    expanded_dirs: &HashSet<String>,
    show_dotfiles: bool,
    filter_query: &str,
    max_rows: usize,
) -> Vec<FileTreeRow> {
    build_visible_file_tree_with_git(
        workspace,
        expanded_dirs,
        show_dotfiles,
        filter_query,
        &HashMap::new(),
        max_rows,
    )
}

pub fn build_visible_file_tree_with_git(
    workspace: &Path,
    expanded_dirs: &HashSet<String>,
    show_dotfiles: bool,
    filter_query: &str,
    git_status_map: &HashMap<String, FileGitStatus>,
    max_rows: usize,
) -> Vec<FileTreeRow> {
    let mut rows = Vec::new();
    let needle = filter_query.trim().to_lowercase();
    collect_dir(
        workspace,
        "",
        0,
        expanded_dirs,
        show_dotfiles,
        &needle,
        git_status_map,
        max_rows,
        &mut rows,
    );
    rows
}

#[allow(clippy::too_many_arguments)]
fn collect_dir(
    root: &Path,
    rel_dir: &str,
    depth: usize,
    expanded_dirs: &HashSet<String>,
    show_dotfiles: bool,
    filter_lower: &str,
    git_status_map: &HashMap<String, FileGitStatus>,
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
        if !show_dotfiles && name.starts_with('.') && name != ".codex" && name != ".github" {
            continue;
        }
        if name == ".git" {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let is_dir = if ft.is_symlink() {
            entry.metadata().map(|m| m.is_dir()).unwrap_or(false)
        } else {
            ft.is_dir()
        };
        if is_dir && SKIP_DIRS.contains(&name.as_str()) {
            continue;
        }
        if is_dir {
            dirs.push(name);
        } else {
            files.push(name);
        }
    }
    dirs.sort_by(|a, b| cmp_ignore_case(a, b));
    files.sort_by(|a, b| cmp_ignore_case(a, b));

    for name in dirs {
        if out.len() >= max_rows {
            return;
        }
        let rel = if rel_dir.is_empty() {
            name.clone()
        } else {
            format!("{rel_dir}/{name}")
        };
        let expanded = expanded_dirs.contains(&rel) || !filter_lower.is_empty();
        if cnx_protocol::util::contains_ignore_case(&name, filter_lower)
            || cnx_protocol::util::contains_ignore_case(&rel, filter_lower)
        {
            let git_status = resolve_entry_git_status(git_status_map, &rel, true);
            out.push(FileTreeRow {
                name,
                rel_path: rel.clone(),
                is_dir: true,
                depth,
                expanded,
                git_status,
            });
        }
        if expanded && (filter_lower.is_empty() || depth < 4) {
            collect_dir(
                root,
                &rel,
                depth + 1,
                expanded_dirs,
                show_dotfiles,
                filter_lower,
                git_status_map,
                max_rows,
                out,
            );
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
        if !cnx_protocol::util::contains_ignore_case(&name, filter_lower)
            && !cnx_protocol::util::contains_ignore_case(&rel, filter_lower)
        {
            continue;
        }
        let git_status = resolve_entry_git_status(git_status_map, &rel, false);
        out.push(FileTreeRow {
            name,
            rel_path: rel,
            is_dir: false,
            depth,
            expanded: false,
            git_status,
        });
    }
}
