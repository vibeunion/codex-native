use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

mod code_inspect;
mod data_preview;
mod devops;
mod env;
mod git_tree;
mod rich_preview;
mod workspace_ops;

pub use code_inspect::*;
pub use data_preview::*;
pub use devops::*;
pub use env::*;
pub use git_tree::*;
pub use rich_preview::*;
pub use workspace_ops::*;

pub struct BoundedCommandOutput {
    pub status: std::process::ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

fn read_pipe_bounded<R: std::io::Read>(mut pipe: R, max_bytes: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len() < max_bytes {
                    let keep = n.min(max_bytes - out.len());
                    out.extend_from_slice(&buf[..keep]);
                    if keep < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    (out, truncated)
}

pub fn run_std_command_bounded(
    cmd: &mut std::process::Command,
    label: &str,
    timeout: std::time::Duration,
    max_stream_bytes: usize,
) -> anyhow::Result<BoundedCommandOutput> {
    cnx_protocol::process::hide_std_console_window(cmd);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn()?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        stdout_pipe
            .map(|p| read_pipe_bounded(p, max_stream_bytes))
            .unwrap_or_default()
    });
    let stderr_handle = std::thread::spawn(move || {
        stderr_pipe
            .map(|p| read_pipe_bounded(p, max_stream_bytes))
            .unwrap_or_default()
    });
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("{label} timed out after {:.1}s", timeout.as_secs_f32());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let (stdout, stdout_truncated) = stdout_handle.join().unwrap_or_default();
    let (stderr, stderr_truncated) = stderr_handle.join().unwrap_or_default();
    Ok(BoundedCommandOutput {
        status,
        stdout,
        stderr,
        stdout_truncated,
        stderr_truncated,
    })
}

pub(super) fn run_command_bounded(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    timeout: std::time::Duration,
    max_stream_bytes: usize,
) -> anyhow::Result<BoundedCommandOutput> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    run_std_command_bounded(&mut cmd, program, timeout, max_stream_bytes)
}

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

use git_tree::cmp_ignore_case;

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

pub fn read_preview_file(
    workspace: &Path,
    rel_path: &str,
    max_bytes: usize,
) -> anyhow::Result<String> {
    use std::io::Read;
    let clean = rel_path.trim().trim_start_matches('/');
    anyhow::ensure!(
        !clean.is_empty() && !clean.contains(".."),
        "Invalid workspace file path"
    );
    let full = workspace.join(clean);
    let root = std::fs::canonicalize(workspace)?;
    let canon = std::fs::canonicalize(&full)?;
    anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
    let file = std::fs::File::open(&canon)?;
    let cap = file
        .metadata()
        .map(|m| (m.len() as usize).min(max_bytes))
        .unwrap_or_else(|_| max_bytes.min(64 * 1024));
    let mut bytes = Vec::with_capacity(cap);
    file.take(max_bytes as u64).read_to_end(&mut bytes)?;
    match String::from_utf8(bytes) {
        Ok(text) => Ok(text),
        Err(err) => {
            let valid_up_to = err.utf8_error().valid_up_to();
            let is_eof_split = err.utf8_error().error_len().is_none();
            let mut raw = err.into_bytes();
            if is_eof_split && valid_up_to > 0 {
                raw.truncate(valid_up_to);
                Ok(String::from_utf8(raw)?)
            } else {
                Ok(String::from_utf8_lossy(&raw).into_owned())
            }
        }
    }
}

pub fn write_workspace_file(workspace: &Path, rel_path: &str, content: &str) -> anyhow::Result<()> {
    let target = resolve_safe_workspace_write_path(workspace, rel_path, true)?;
    std::fs::write(&target, content)?;
    Ok(())
}

pub(crate) fn validate_safe_rel_path(rel_path: &str) -> anyhow::Result<PathBuf> {
    let trimmed = rel_path.trim().trim_start_matches('/');
    anyhow::ensure!(!trimmed.is_empty(), "Relative path cannot be empty");
    let rel = PathBuf::from(trimmed);
    let mut normalized = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                anyhow::ensure!(part != ".git", "Refusing to modify .git internals");
                normalized.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                anyhow::bail!("Unsafe path component in '{rel_path}'");
            }
        }
    }
    anyhow::ensure!(
        normalized.as_os_str() != "",
        "Relative path cannot be empty"
    );
    Ok(normalized)
}

pub fn resolve_safe_workspace_existing_path(
    workspace: &Path,
    rel_path: &str,
) -> anyhow::Result<PathBuf> {
    let clean = validate_safe_rel_path(rel_path)?;
    let root = std::fs::canonicalize(workspace)?;
    let components: Vec<std::ffi::OsString> = clean
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_os_string()),
            _ => None,
        })
        .collect();
    anyhow::ensure!(!components.is_empty(), "Relative path cannot be empty");
    let mut cur = root.clone();
    for part in &components {
        cur.push(part);
        let meta = std::fs::symlink_metadata(&cur)
            .map_err(|e| anyhow::anyhow!("Invalid target path '{}': {e}", cur.display()))?;
        anyhow::ensure!(
            !meta.file_type().is_symlink(),
            "Refusing to traverse symlink inside workspace: {}",
            cur.display()
        );
        let canon = std::fs::canonicalize(&cur)?;
        anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
    }
    let canon = std::fs::canonicalize(&cur)?;
    anyhow::ensure!(
        canon.starts_with(&root) && canon != root,
        "Invalid target path"
    );
    Ok(canon)
}

pub(crate) fn resolve_safe_workspace_write_path(
    workspace: &Path,
    rel_path: &str,
    create_parents: bool,
) -> anyhow::Result<PathBuf> {
    let clean = validate_safe_rel_path(rel_path)?;
    let root = std::fs::canonicalize(workspace)?;
    let components: Vec<std::ffi::OsString> = clean
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_os_string()),
            _ => None,
        })
        .collect();
    anyhow::ensure!(!components.is_empty(), "Relative path cannot be empty");

    let mut cur = root.clone();
    for part in &components[..components.len().saturating_sub(1)] {
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                anyhow::ensure!(
                    !meta.file_type().is_symlink(),
                    "Refusing to traverse symlink inside workspace: {}",
                    cur.display()
                );
                anyhow::ensure!(
                    meta.file_type().is_dir(),
                    "Parent path is not a directory: {}",
                    cur.display()
                );
                let canon = std::fs::canonicalize(&cur)?;
                anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if create_parents {
                    std::fs::create_dir(&cur)?;
                    let canon = std::fs::canonicalize(&cur)?;
                    anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
                }
            }
            Err(err) => return Err(err.into()),
        }
    }

    let parent_base = if cur == root {
        root.clone()
    } else if create_parents || cur.exists() {
        let canon = std::fs::canonicalize(&cur)?;
        anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
        canon
    } else {
        cur
    };

    let target = parent_base.join(&components[components.len() - 1]);
    match std::fs::symlink_metadata(&target) {
        Ok(meta) => {
            anyhow::ensure!(
                !meta.file_type().is_symlink(),
                "Refusing to write through symlink: {}",
                target.display()
            );
            let canon = std::fs::canonicalize(&target)?;
            anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    Ok(target)
}

pub fn create_workspace_entry(
    workspace: &Path,
    rel_path: &str,
    is_dir: bool,
) -> anyhow::Result<PathBuf> {
    let target = resolve_safe_workspace_write_path(workspace, rel_path, true)?;
    let root = std::fs::canonicalize(workspace)?;
    match std::fs::symlink_metadata(&target) {
        Ok(_) => anyhow::bail!("Target already exists"),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    if is_dir {
        std::fs::create_dir(&target)?;
    } else {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)?;
    }
    let canon = std::fs::canonicalize(&target)?;
    anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
    Ok(canon)
}

pub fn rename_workspace_entry(
    workspace: &Path,
    old_rel: &str,
    new_rel: &str,
) -> anyhow::Result<PathBuf> {
    let root = std::fs::canonicalize(workspace)?;
    let src = resolve_safe_workspace_existing_path(workspace, old_rel)?;
    let dst = resolve_safe_workspace_write_path(workspace, new_rel, true)?;
    anyhow::ensure!(
        std::fs::symlink_metadata(&dst).is_err(),
        "Destination already exists"
    );
    std::fs::rename(&src, &dst)?;
    let canon_dst = std::fs::canonicalize(&dst)?;
    anyhow::ensure!(
        canon_dst.starts_with(&root),
        "Destination escapes workspace"
    );
    Ok(canon_dst)
}

pub fn delete_workspace_entry(workspace: &Path, rel_path: &str) -> anyhow::Result<()> {
    let target = resolve_safe_workspace_existing_path(workspace, rel_path)?;
    if target.is_dir() {
        std::fs::remove_dir_all(&target)?;
    } else {
        std::fs::remove_file(&target)?;
    }
    Ok(())
}

pub fn write_code_block_to_workspace(
    workspace: &Path,
    rel_path: &str,
    content: &str,
) -> anyhow::Result<PathBuf> {
    let root = std::fs::canonicalize(workspace)?;
    let target = resolve_safe_workspace_write_path(workspace, rel_path, true)?;
    std::fs::write(&target, content)?;
    let canon = std::fs::canonicalize(&target)?;
    anyhow::ensure!(canon.starts_with(&root), "Path escapes workspace");
    Ok(canon)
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
    format!(
        "`{rel_path}:L{lo}-L{hi}`\n```\n{}\n```",
        selected.join("\n")
    )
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
        std::fs::write(
            dir.path().join("src/lib.rs"),
            "pub fn one() {}\npub fn two() {}\npub fn three() {}\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("target/ignored.txt"), "skip").unwrap();

        let mut expanded = HashSet::new();
        let collapsed = build_visible_file_tree(dir.path(), &expanded, 100);
        assert!(collapsed.iter().any(|r| r.rel_path == "src" && r.is_dir));
        assert!(!collapsed.iter().any(|r| r.rel_path == "target"));
        assert!(!collapsed.iter().any(|r| r.rel_path == "src/lib.rs"));

        expanded.insert("src".into());
        let open = build_visible_file_tree(dir.path(), &expanded, 100);
        assert!(open
            .iter()
            .any(|r| r.rel_path == "src/lib.rs" && r.depth == 1));

        let content = read_preview_file(dir.path(), "src/lib.rs", 8192).unwrap();
        let snippet = format_line_range_snippet("src/lib.rs", &content, 1, 2);
        assert!(snippet.contains("src/lib.rs:L1-L2"));
        assert!(snippet.contains("pub fn two()"));

        std::fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
        let without_dot =
            build_visible_file_tree_with_options(dir.path(), &expanded, false, "", 100);
        assert!(!without_dot.iter().any(|r| r.rel_path == ".env"));
        let with_dot = build_visible_file_tree_with_options(dir.path(), &expanded, true, "", 100);
        assert!(with_dot.iter().any(|r| r.rel_path == ".env"));
        let filtered =
            build_visible_file_tree_with_options(dir.path(), &expanded, true, "lib", 100);
        assert!(filtered.iter().any(|r| r.rel_path == "src/lib.rs"));
        assert!(!filtered.iter().any(|r| r.rel_path == ".env"));

        assert!(create_workspace_entry(dir.path(), "../escape.txt", false).is_err());
        assert!(create_workspace_entry(dir.path(), ".git/hooks/evil", false).is_err());
        create_workspace_entry(dir.path(), "notes/todo.md", false).unwrap();
        assert!(dir.path().join("notes/todo.md").is_file());
        rename_workspace_entry(dir.path(), "notes/todo.md", "notes/done.md").unwrap();
        assert!(dir.path().join("notes/done.md").is_file());
        delete_workspace_entry(dir.path(), "notes/done.md").unwrap();
        assert!(!dir.path().join("notes/done.md").exists());

        assert!(write_code_block_to_workspace(dir.path(), "../evil.rs", "x").is_err());
        assert!(write_code_block_to_workspace(dir.path(), ".git/config", "x").is_err());
        let written =
            write_code_block_to_workspace(dir.path(), "src/gen.rs", "pub fn g() {}\n").unwrap();
        assert!(written.ends_with("src/gen.rs"));
        assert_eq!(
            std::fs::read_to_string(&written).unwrap(),
            "pub fn g() {}\n"
        );

        let mut names = vec!["zeta.rs", "Alpha.rs", "beta.rs"];
        names.sort_by(|a, b| cmp_ignore_case(a, b));
        assert_eq!(names, vec!["Alpha.rs", "beta.rs", "zeta.rs"]);
    }

    #[test]
    fn env_editor_preserves_comments_compares_example_and_checks_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".env"),
            "# Database\nDB_URL=postgres://localhost/app\nexport API_KEY=secret\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join(".env.example"),
            "DB_URL=\nAPI_KEY=\nREDIS_URL=\n",
        )
        .unwrap();

        let snap = load_workspace_env_snapshot(dir.path(), ".env").unwrap();
        assert!(snap.exists);
        assert_eq!(snap.entries.len(), 2);
        assert_eq!(snap.entries[1].key, "API_KEY");
        assert_eq!(snap.missing_from_example, vec!["REDIS_URL".to_string()]);
        assert!(!snap.gitignored);

        std::fs::write(dir.path().join(".gitignore"), "target/\n.env\n").unwrap();
        let (synced, added) = sync_missing_env_keys_from_example(dir.path(), ".env").unwrap();
        assert_eq!(added, 1);
        assert!(synced.gitignored);
        assert!(synced.missing_from_example.is_empty());

        let updated = save_workspace_env_key(dir.path(), ".env", "API_KEY", "rotated-123").unwrap();
        assert!(updated
            .entries
            .iter()
            .any(|e| e.key == "API_KEY" && e.value == "rotated-123"));
        let raw_after = std::fs::read_to_string(dir.path().join(".env")).unwrap();
        assert!(raw_after.contains("# Database"));
        assert!(raw_after.contains("export API_KEY=rotated-123"));

        let removed = delete_workspace_env_key(dir.path(), ".env", "REDIS_URL").unwrap();
        assert!(!removed.entries.iter().any(|e| e.key == "REDIS_URL"));
        assert!(load_workspace_env_snapshot(dir.path(), "../.env").is_err());
    }

    #[test]
    fn parses_lsof_and_netstat_listening_ports() {
        let lsof = "\
COMMAND     PID USER   FD   TYPE DEVICE SIZE/OFF NODE NAME
node      12345 zhd    22u  IPv6 0x1234 0t0      TCP 127.0.0.1:3000 (LISTEN)
vite      12345 zhd    23u  IPv6 0x1235 0t0      TCP [::1]:3000 (LISTEN)
cargo-web 67890 zhd    11u  IPv4 0x9999 0t0      TCP *:8080 (LISTEN)
";
        let ports = parse_lsof_listen_output(lsof);
        assert_eq!(ports.len(), 2);
        assert_eq!(ports[0].port, 3000);
        assert_eq!(ports[0].pid, 12345);
        assert_eq!(ports[0].process_name, "node");
        assert_eq!(ports[1].port, 8080);

        let netstat = "\
Active Connections
  Proto  Local Address          Foreign Address        State           PID
  TCP    0.0.0.0:5173           0.0.0.0:0              LISTENING       4321
  TCP    127.0.0.1:9000         127.0.0.1:55555        ESTABLISHED     4321
";
        let win = parse_netstat_listen_output(netstat);
        assert_eq!(win.len(), 1);
        assert_eq!(win[0].port, 5173);
        assert_eq!(win[0].pid, 4321);
        assert!(terminate_local_pid(1).is_err());
    }

    #[test]
    fn previews_code_block_diff_and_parses_containers() {
        let dir = tempfile::tempdir().unwrap();
        let new_prev =
            preview_code_block_diff(dir.path(), "src/new.rs", "fn a() {}\nfn b() {}\n").unwrap();
        assert!(new_prev.is_new_file);
        assert_eq!(new_prev.added_lines, 2);
        assert_eq!(new_prev.removed_lines, 0);

        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/mod.rs"), "line1\nold\nline3\n").unwrap();
        let mod_prev =
            preview_code_block_diff(dir.path(), "src/mod.rs", "line1\nnew1\nnew2\nline3\n")
                .unwrap();
        assert!(!mod_prev.is_new_file);
        assert_eq!(mod_prev.removed_lines, 1);
        assert_eq!(mod_prev.added_lines, 2);
        assert!(mod_prev.diff_excerpt.contains("- old"));
        assert!(mod_prev.diff_excerpt.contains("+ new1"));
        assert!(preview_code_block_diff(dir.path(), "../evil.rs", "x").is_err());

        let ndjson = r#"{"ID":"a1b2c3d4e5f6789","Names":"web-dev","Image":"node:20","State":"running","Status":"Up 2h","Ports":"0.0.0.0:3000->3000/tcp"}
{"Id":"ffeeddccbbaa1122","Names":["redis-local"],"Image":"redis:7","State":"exited","Status":"Exited (0)","Ports":""}"#;
        let parsed = parse_docker_ps_json_lines(ndjson);
        assert!(parsed.len() == 2);
        assert_eq!(parsed[0].name, "web-dev");
        assert_eq!(parsed[0].state, "running");
        assert_eq!(parsed[1].name, "redis-local");
        assert!(control_local_container("docker", "abc123", "rm").is_err());
    }

    #[test]
    fn parses_http_headers_and_formats_json_body() {
        let headers = parse_http_header_lines(
            "# comment\nContent-Type: application/json\nAuthorization: Bearer tok:123\nbad line\n",
        );
        assert_eq!(headers.len(), 2);
        assert_eq!(
            headers[1],
            ("Authorization".to_string(), "Bearer tok:123".to_string())
        );

        let (pretty, truncated) = format_http_response_body(r#"{"ok":true,"n":42}"#, 1024);
        assert!(!truncated);
        assert!(pretty.contains('\n'));
        assert!(pretty.contains("\"ok\": true"));

        let (clipped, was_clipped) = format_http_response_body("abcdefghij", 4);
        assert!(was_clipped);
        assert_eq!(clipped, "abcd");
    }

    #[test]
    fn inspects_cargo_package_and_pyproject_manifests() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            r#"
[package]
name = "demo"
[dependencies]
serde = "1.0"
tokio = { version = "1.40", features = ["full"] }
[dev-dependencies]
tempfile = "3.10"
"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"dependencies":{"react":"^19.0.0"},"devDependencies":{"vite":"^6.0.0"}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("pyproject.toml"),
            r#"
[project]
name = "pyapp"
dependencies = [
  "fastapi>=0.115.0",
  "httpx",
]
"#,
        )
        .unwrap();

        let report = inspect_workspace_dependencies(dir.path());
        assert_eq!(report.manifests_found.len(), 3);
        assert!(report.items.iter().any(|d| d.ecosystem == "Cargo"
            && d.name == "tokio"
            && d.version_req == "1.40"
            && !d.dev));
        assert!(report
            .items
            .iter()
            .any(|d| d.ecosystem == "Cargo" && d.name == "tempfile" && d.dev));
        assert!(report
            .items
            .iter()
            .any(|d| d.ecosystem == "npm" && d.name == "vite" && d.dev));
        assert!(report.items.iter().any(|d| d.ecosystem == "Python"
            && d.name == "fastapi"
            && d.version_req == ">=0.115.0"));
    }

    #[test]
    fn scans_and_safely_cleans_whitelisted_build_caches_only() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("target/debug")).unwrap();
        std::fs::create_dir_all(dir.path().join("web/node_modules/pkg")).unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("target/debug/bin"), vec![1u8; 2048]).unwrap();
        std::fs::write(
            dir.path().join("web/node_modules/pkg/index.js"),
            "export {};\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();

        let found = scan_workspace_build_caches(dir.path());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].rel_path, "target");
        assert!(found[0].size_bytes >= 2048);

        assert!(clean_workspace_build_cache(dir.path(), "src").is_err());
        assert!(clean_workspace_build_cache(dir.path(), "../escape").is_err());

        let freed = clean_workspace_build_cache(dir.path(), "target").unwrap();
        assert!(freed >= 2048);
        assert!(!dir.path().join("target").exists());
        assert!(dir.path().join("src/main.rs").exists());
    }

    #[test]
    fn extracts_multilang_file_symbol_outline() {
        let rust_src =
            "pub struct Config {\n  x: u32,\n}\npub async fn run_server() {}\nimpl Config {}\n";
        let rs = extract_file_symbol_outline(rust_src, "src/main.rs");
        assert_eq!(rs.len(), 3);
        assert_eq!(rs[0].kind, "struct");
        assert_eq!(rs[0].name, "Config");
        assert_eq!(rs[1].kind, "fn");
        assert_eq!(rs[1].name, "run_server");

        let ts_src = "export interface User { id: string }\nexport const fetchUser = async (id: string) => {}\nfunction helper() {}\n";
        let ts = extract_file_symbol_outline(ts_src, "web/api.ts");
        assert_eq!(ts.len(), 3);
        assert_eq!(ts[0].kind, "interface");
        assert_eq!(ts[1].name, "fetchUser");

        let py_src = "class Worker:\n    async def step(self):\n        pass\n";
        let py = extract_file_symbol_outline(py_src, "app.py");
        assert_eq!(py.len(), 2);
        assert_eq!(py[1].kind, "def");
        assert_eq!(py[1].name, "step");
    }

    #[test]
    fn inspects_and_queries_sqlite_readonly_and_blocks_writes() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("local.sqlite");
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);
                 INSERT INTO users (id, name) VALUES (1, 'Alice'), (2, 'Bob');",
            )
            .unwrap();
        }
        assert!(is_sqlite_path("data/local.sqlite"));
        assert!(!is_sqlite_path("src/main.rs"));

        let schema = inspect_sqlite_schema_readonly(dir.path(), "local.sqlite", 10).unwrap();
        assert_eq!(schema.tables.len(), 1);
        assert_eq!(schema.tables[0].name, "users");
        assert_eq!(schema.tables[0].row_count, 2);
        assert_eq!(schema.rows.len(), 2);

        let (cols, rows, trunc) = run_sqlite_readonly_query(
            dir.path(),
            "local.sqlite",
            "SELECT name FROM users WHERE id = 2",
            10,
        )
        .unwrap();
        assert!(!trunc);
        assert_eq!(cols, vec!["name".to_string()]);
        assert_eq!(rows, vec![vec!["Bob".to_string()]]);

        assert!(!is_readonly_sql_statement("DROP TABLE users"));
        assert!(!is_readonly_sql_statement("SELECT 1; DELETE FROM users"));
        assert!(
            run_sqlite_readonly_query(dir.path(), "local.sqlite", "DROP TABLE users", 10).is_err()
        );
        assert!(inspect_sqlite_schema_readonly(dir.path(), "../evil.sqlite", 10).is_err());
    }

    #[test]
    fn detects_quality_tools_and_redacts_diagnostic_report() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname=\"x\"\n").unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts":{"lint":"eslint .","typecheck":"tsc --noEmit"}}"#,
        )
        .unwrap();
        let tools = detect_workspace_quality_tools(dir.path());
        assert!(tools.iter().any(|t| t.id == "cargo-clippy"));
        assert!(tools.iter().any(|t| t.id == "npm-lint"));
        assert!(tools.iter().any(|t| t.id == "npm-typecheck"));

        let fake_sk = format!("{}{}", "sk-", "1234567890abcdefghij");
        let redacted = redact_diagnostic_text(&format!(
            "Failed at /Users/alice/project/src/main.rs with key {fake_sk}"
        ));
        assert!(redacted.contains("~/project/src/main.rs"));
        assert!(!redacted.contains("/Users/alice"));
        assert!(!redacted.contains(&fake_sk));

        let rep = collect_local_environment_report(
            dir.path(),
            "feat/wave17",
            Some(&format!("err in {fake_sk}")),
        );
        assert!(rep.contains("feat/wave17"));
        assert!(!rep.contains(&fake_sk));
    }

    #[test]
    fn detects_rust_ts_python_and_go_single_tests() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("vitest.config.ts"), "export default {}").unwrap();

        let rs_code =
            "#[tokio::test(flavor = \"multi_thread\")]\nasync fn handles_stream_ok() {}\n";
        let rs_tests = detect_file_tests(dir.path(), "crates/cnx-app/src/review.rs", rs_code);
        assert_eq!(rs_tests.len(), 1);
        assert_eq!(rs_tests[0].name, "handles_stream_ok");
        assert_eq!(
            rs_tests[0].command,
            "cargo test -p cnx-app handles_stream_ok -- --nocapture"
        );

        let ts_code = "it(\"renders user avatar\", () => {});\n";
        let ts_tests = detect_file_tests(dir.path(), "src/avatar.test.ts", ts_code);
        assert_eq!(ts_tests.len(), 1);
        assert_eq!(ts_tests[0].runner, "vitest");
        assert!(ts_tests[0].command.contains("-t 'renders user avatar'"));

        let py_tests = detect_file_tests(
            dir.path(),
            "tests/test_api.py",
            "def test_health():\n    pass\n",
        );
        assert_eq!(py_tests.len(), 1);
        assert_eq!(
            py_tests[0].command,
            "pytest 'tests/test_api.py' -k test_health -v"
        );

        let go_tests = detect_file_tests(
            dir.path(),
            "pkg/srv/api_test.go",
            "func TestHandler(t *testing.T) {}\n",
        );
        assert_eq!(go_tests.len(), 1);
        assert_eq!(
            go_tests[0].command,
            "go test './pkg/srv' -run '^TestHandler$' -v"
        );
    }

    #[test]
    fn parses_and_filters_csv_tsv_and_jsonl_tabular_previews() {
        assert!(is_tabular_data_path("metrics.CSV"));
        assert!(is_tabular_data_path("logs.jsonl"));
        assert!(!is_tabular_data_path("src/main.rs"));

        let csv_src = "id,name,note\n1,\"Alice, A.\",\"says \"\"hi\"\"\"\n2,Bob,ok\n";
        let csv = parse_tabular_preview("users.csv", csv_src, 50);
        assert_eq!(csv.format, "CSV");
        assert_eq!(csv.headers, vec!["id", "name", "note"]);
        assert_eq!(csv.rows[0], vec!["1", "Alice, A.", "says \"hi\""]);
        let hits = filter_tabular_rows(&csv, "alice");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 0);

        let tsv = parse_tabular_preview("data.tsv", "col_a\tcol_b\n10\t20\n", 50);
        assert_eq!(tsv.format, "TSV");
        assert_eq!(tsv.rows[0], vec!["10", "20"]);

        let jsonl = parse_tabular_preview(
            "events.jsonl",
            "{\"event\":\"login\",\"ok\":true}\n{\"event\":\"logout\",\"user\":\"bob\"}\n",
            50,
        );
        assert_eq!(jsonl.format, "JSONL");
        assert_eq!(jsonl.headers, vec!["event", "ok", "user"]);
        assert_eq!(jsonl.rows[1], vec!["logout", "", "bob"]);
    }

    #[test]
    fn probes_png_gif_jpeg_and_webp_dimensions_and_repeat_runs() {
        let mut png = vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
        ];
        png.extend_from_slice(&1280u32.to_be_bytes());
        png.extend_from_slice(&720u32.to_be_bytes());
        assert_eq!(probe_image_dimensions(&png), Some(("PNG", 1280, 720)));

        let gif = b"GIF89a\x40\x01\xf0\x00";
        assert_eq!(probe_image_dimensions(gif), Some(("GIF", 320, 240)));

        let jpg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x02,
            0x58, 0x03, 0x20, 0x03, 0x01, 0x11, 0x00,
        ];
        assert_eq!(probe_image_dimensions(&jpg), Some(("JPEG", 800, 600)));

        let mut webp = b"RIFF\x00\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x00\x00\x00\x00".to_vec();
        // width - 1 = 1919 (0x00077F LE), height - 1 = 1079 (0x000437 LE)
        webp.extend_from_slice(&[0x7F, 0x07, 0x00, 0x37, 0x04, 0x00]);
        assert_eq!(probe_image_dimensions(&webp), Some(("WebP", 1920, 1080)));

        let rep = summarize_repeat_runs(
            "cargo test foo".into(),
            vec![
                RepeatRunIteration {
                    run_index: 1,
                    exit_code: 0,
                    duration_ms: 100,
                    output_tail: "ok".into(),
                },
                RepeatRunIteration {
                    run_index: 2,
                    exit_code: 101,
                    duration_ms: 250,
                    output_tail: "assertion failed".into(),
                },
                RepeatRunIteration {
                    run_index: 3,
                    exit_code: 0,
                    duration_ms: 150,
                    output_tail: "ok".into(),
                },
            ],
        );
        assert_eq!(rep.passed, 2);
        assert_eq!(rep.failed, 1);
        assert_eq!(rep.min_ms, 100);
        assert_eq!(rep.avg_ms, 166);
        assert_eq!(rep.max_ms, 250);
        assert_eq!(rep.first_failure_output, "assertion failed");
    }

    #[test]
    fn read_preview_file_bounds_large_files_and_utf8_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let big = "a".repeat(256 * 1024);
        std::fs::write(dir.path().join("huge.log"), &big).unwrap();
        let bounded = read_preview_file(dir.path(), "huge.log", 4096).unwrap();
        assert_eq!(bounded.len(), 4096);

        // Multi-byte UTF-8 boundary: "abc" (3 bytes) + "中" (3 bytes); limit 4 cuts inside "中".
        std::fs::write(dir.path().join("utf8.txt"), "abc中文").unwrap();
        let safe = read_preview_file(dir.path(), "utf8.txt", 4).unwrap();
        assert_eq!(safe, "abc");
    }

    #[test]
    fn discovers_tasks_and_extracts_file_refs() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::write(ws.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(ws.join("app.py"), "print('hi')\n").unwrap();
        std::fs::write(
            ws.join("Makefile"),
            "build: # compile\n\tcargo build\n.PHONY: build\n",
        )
        .unwrap();
        std::fs::write(ws.join("justfile"), "test-all:\n  cargo test\n").unwrap();
        std::fs::write(
            ws.join("Taskfile.yml"),
            "version: '3'\ntasks:\n  lint:\n    cmds: []\n",
        )
        .unwrap();
        std::fs::write(ws.join("package.json"), r#"{"scripts":{"dev":"vite"}}"#).unwrap();
        std::fs::write(
            ws.join("Cargo.toml"),
            "[package]\nname=\"demo\"\n[[bin]]\nname=\"cli\"\n",
        )
        .unwrap();

        let tasks = discover_workspace_tasks(ws);
        assert!(tasks.iter().any(|t| t.command == "make build"));
        assert!(tasks.iter().any(|t| t.command == "just test-all"));
        assert!(tasks.iter().any(|t| t.command == "task lint"));
        assert!(tasks.iter().any(|t| t.command == "npm run dev"));
        assert!(tasks.iter().any(|t| t.command == "cargo run --bin cli"));

        let trace =
            "error at src/main.rs:42:5\nFile \"app.py\", line 18, in <module>\nmissing/nope.rs:9\n";
        let refs = extract_workspace_file_refs(ws, trace, 10);
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].rel_path, "src/main.rs");
        assert_eq!(refs[0].line, 42);
        assert_eq!(refs[0].col, Some(5));
        assert_eq!(refs[1].rel_path, "app.py");
        assert_eq!(refs[1].line, 18);
    }

    #[test]
    fn parses_markdown_blocks_inspects_json_and_roundtrips_terminal_snippets() {
        let md = "# Title\n\nParagraph text.\n\n> Quoted note\n\n- [x] Done\n- [ ] Todo\n\n```rust\nlet x = 1;\n```\n---\n";
        let blocks = parse_markdown_preview(md);
        assert!(matches!(
            blocks[0],
            MarkdownPreviewBlock::Heading { level: 1, .. }
        ));
        assert!(blocks
            .iter()
            .any(|b| matches!(b, MarkdownPreviewBlock::TaskItem { checked: true, .. })));
        assert!(blocks.iter().any(
            |b| matches!(b, MarkdownPreviewBlock::CodeBlock { ref lang, .. } if lang == "rust")
        ));
        assert!(blocks
            .iter()
            .any(|b| matches!(b, MarkdownPreviewBlock::Divider)));

        let ok_json = inspect_json_document(r#"{"app":{"port":3000},"name":"codex"}"#);
        assert!(ok_json.valid);
        assert!(ok_json.pretty.contains('\n'));
        assert!(ok_json.key_paths.contains(&"app.port".to_string()));
        assert!(!inspect_json_document("{bad").valid);

        let dir = tempfile::tempdir().unwrap();
        let mut store = TerminalSnippetStore {
            pinned: vec!["cargo check".into()],
            history: Vec::new(),
        };
        record_terminal_command(&mut store, "cargo test");
        record_terminal_command(&mut store, "cargo check");
        record_terminal_command(&mut store, "cargo test");
        assert_eq!(store.history[0], "cargo test");
        save_terminal_snippets(dir.path(), &store).unwrap();
        let loaded = load_terminal_snippets(dir.path());
        assert_eq!(loaded, store);
        assert_eq!(filter_terminal_commands(&loaded.pinned, "check").len(), 1);
    }

    #[test]
    fn wave20_local_diff_hex_sha256_and_config_lint() {
        let diff = compute_local_line_diff("a.rs", "fn a() {}\nold\n", "b.rs", "fn a() {}\nnew\n");
        assert_eq!(diff.added, 1);
        assert_eq!(diff.removed, 1);
        assert_eq!(diff.lines.len(), 3);
        assert_eq!(diff.lines[0].kind, LocalDiffKind::Context);
        assert_eq!(diff.lines[1].kind, LocalDiffKind::Removed);
        assert_eq!(diff.lines[2].kind, LocalDiffKind::Added);

        // NIST / FIPS 180-4 SHA-256 vectors
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        for len in [0usize, 55, 56, 63, 64, 65, 1000] {
            let payload: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let mut streamed = Sha256Hasher::new();
            for chunk in payload.chunks(17) {
                streamed.update(chunk);
            }
            assert_eq!(streamed.finalize_hex(), sha256_hex(&payload));
        }

        assert_eq!(detect_binary_magic(b"\x7fELF\x02\x01"), "ELF Executable");
        assert_eq!(detect_binary_magic(b"%PDF-1.7\n"), "PDF Document");
        assert_eq!(detect_binary_magic(b"\x89PNG\r\n\x1a\n"), "PNG Image");

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("bin.dat"), b"HelloBinary\x00\x01\xff").unwrap();
        let inspect = inspect_binary_file_head(dir.path(), "bin.dat", 64).unwrap();
        assert_eq!(inspect.file_size, 14);
        assert_eq!(inspect.sha256_hex.len(), 64);
        assert!(!inspect.hex_lines.is_empty());
        assert!(inspect.hex_lines[0].contains("48 65 6c 6c"));

        assert!(is_toml_or_yaml_path("Cargo.toml"));
        assert!(is_toml_or_yaml_path(".github/workflows/ci.yml"));
        let toml_res = inspect_toml_or_yaml(
            "Cargo.toml",
            "[package]\nname = \"app\"\n[package]\nversion = \"1.0\"\n",
        );
        assert_eq!(toml_res.format, "TOML");
        assert_eq!(toml_res.sections.len(), 2);
        assert!(toml_res
            .findings
            .iter()
            .any(|f| f.message.contains("Duplicate TOML table")));

        let yaml_res = inspect_toml_or_yaml(
            "ci.yml",
            "name: CI\non:\n  push:\n\tbad_tab: true\nname: dup\n",
        );
        assert_eq!(yaml_res.format, "YAML");
        assert!(yaml_res.findings.iter().any(|f| f.message.contains("tab")));
        assert!(yaml_res
            .findings
            .iter()
            .any(|f| f.message.contains("Duplicate top-level YAML key")));
        assert_eq!(yaml_res.sections[0].path, "name");
        assert_eq!(yaml_res.sections[1].path, "on");
        assert_eq!(yaml_res.sections[2].path, "on.push");
    }

    #[test]
    fn extract_workspace_file_refs_parses_tracebacks_and_skips_urls_and_timestamps() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "fn a() {}\n").unwrap();
        std::fs::write(dir.path().join("app.py"), "x = 1\n").unwrap();

        let text = "\
12:34:56 ERROR https://127.0.0.1:8080/api
  --> src/lib.rs:12:4
  File \"app.py\", line 7
duplicate src/lib.rs:12:9
missing/nope.rs:5
";
        let refs = extract_workspace_file_refs(dir.path(), text, 6);
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].rel_path, "src/lib.rs");
        assert_eq!(refs[0].line, 12);
        assert_eq!(refs[0].col, Some(4));
        assert_eq!(refs[1].rel_path, "app.py");
        assert_eq!(refs[1].line, 7);
    }

    #[cfg(unix)]
    #[test]
    fn run_command_bounded_handles_output_truncation_and_timeout() {
        let ok = run_command_bounded(
            "sh",
            &["-c", "printf hello"],
            None,
            std::time::Duration::from_secs(2),
            1024,
        )
        .unwrap();
        assert!(ok.status.success());
        assert_eq!(ok.stdout, b"hello");
        assert!(!ok.stdout_truncated);

        let trunc = run_command_bounded(
            "sh",
            &["-c", "head -c 2048 /dev/zero | tr '\\0' 'a'"],
            None,
            std::time::Duration::from_secs(2),
            64,
        )
        .unwrap();
        assert!(trunc.status.success());
        assert_eq!(trunc.stdout.len(), 64);
        assert!(trunc.stdout.iter().all(|&b| b == b'a'));
        assert!(trunc.stdout_truncated);

        let started = std::time::Instant::now();
        let err = run_command_bounded(
            "sleep",
            &["5"],
            None,
            std::time::Duration::from_millis(150),
            1024,
        )
        .err()
        .expect("sleep should time out");
        assert!(err.to_string().contains("timed out"));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[test]
    fn workspace_writes_reject_symlinks_and_git_internals() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let ws = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret_out = outside.path().join("outside.txt");
        std::fs::write(&secret_out, "secret").unwrap();
        std::fs::create_dir_all(ws.path().join(".git")).unwrap();

        // Symlinked directory & file inside workspace must be rejected on writes, renames, deletes, env.
        symlink(outside.path(), ws.path().join("link_dir")).unwrap();
        symlink(&secret_out, ws.path().join("link.txt")).unwrap();
        symlink(&secret_out, ws.path().join(".env")).unwrap();

        assert!(write_workspace_file(ws.path(), "link_dir/pwn.txt", "x").is_err());
        assert!(write_workspace_file(ws.path(), "link.txt", "x").is_err());
        assert!(write_workspace_file(ws.path(), ".git/hooks/pre-commit", "x").is_err());
        assert!(create_workspace_entry(ws.path(), "link_dir/new.txt", false).is_err());
        assert!(create_workspace_entry(ws.path(), "link.txt", false).is_err());
        assert!(delete_workspace_entry(ws.path(), "link.txt").is_err());
        assert!(save_workspace_env_key(ws.path(), ".env", "API_KEY", "123").is_err());

        // Safe `.env.local` atomic write sets 0600 on Unix.
        save_workspace_env_key(ws.path(), ".env.local", "API_KEY", "secret").unwrap();
        let mode = std::fs::metadata(ws.path().join(".env.local"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::read_to_string(&secret_out).unwrap(), "secret");
    }
}
