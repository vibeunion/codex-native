use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeHydrateConfig {
    #[serde(default)]
    pub copy_files: Vec<String>,
    #[serde(default)]
    pub symlink_paths: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeHydrateReport {
    pub copied: Vec<String>,
    pub symlinked: Vec<String>,
}

fn is_safe_relative_asset_path(rel: &str) -> bool {
    let p = Path::new(rel.trim());
    !rel.trim().is_empty()
        && !p.is_absolute()
        && !p.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::RootDir
            )
        })
}

pub fn read_worktree_hydrate_json(repo_dir: &Path) -> (PathBuf, String) {
    let path = repo_dir.join(".codex").join("worktree.json");
    if let Ok(raw) = std::fs::read_to_string(&path) {
        return (path, raw);
    }
    let template = serde_json::to_string_pretty(&WorktreeHydrateConfig {
        copy_files: vec![".env.local".to_string()],
        symlink_paths: Vec::new(),
    })
    .unwrap_or_else(|_| {
        "{\n  \"copy_files\": [\".env.local\"],\n  \"symlink_paths\": []\n}\n".into()
    });
    (path, template)
}

pub fn save_worktree_hydrate_json(repo_dir: &Path, raw: &str) -> Result<PathBuf> {
    let parsed: WorktreeHydrateConfig =
        serde_json::from_str(raw).context("Invalid JSON schema for .codex/worktree.json")?;
    for path_str in parsed.copy_files.iter().chain(parsed.symlink_paths.iter()) {
        anyhow::ensure!(
            is_safe_relative_asset_path(path_str),
            "Unsafe relative asset path in .codex/worktree.json: {path_str}"
        );
    }
    let path = repo_dir.join(".codex").join("worktree.json");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, raw)?;
    Ok(path)
}

pub fn parse_worktreeinclude(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
            continue;
        }
        let normalized = trimmed
            .replace('\\', "/")
            .trim_start_matches("./")
            .trim_matches('/')
            .to_string();
        if normalized.is_empty()
            || normalized.starts_with('/')
            || normalized
                .split('/')
                .any(|seg| seg == ".." || seg == ".git")
        {
            continue;
        }
        if !out.contains(&normalized) {
            out.push(normalized);
        }
    }
    out
}

fn wildcard_segment_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_idx, mut match_idx) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn worktreeinclude_pattern_matches_rel(pattern: &str, rel: &str) -> bool {
    if !pattern.contains('/') {
        let fname = rel.rsplit('/').next().unwrap_or(rel);
        return wildcard_segment_matches(pattern, rel) || wildcard_segment_matches(pattern, fname);
    }
    let p_parts: Vec<&str> = pattern.split('/').collect();
    let r_parts: Vec<&str> = rel.split('/').collect();
    if p_parts.len() != r_parts.len() {
        return false;
    }
    p_parts
        .iter()
        .zip(r_parts.iter())
        .all(|(pp, rp)| wildcard_segment_matches(pp, rp))
}

fn expand_worktreeinclude_patterns(
    repo_dir: &Path,
    canon_repo: &Path,
    patterns: &[String],
) -> Vec<String> {
    const MAX_INCLUDE_MATCHES: usize = 64;
    let mut matched = Vec::new();
    let mut glob_patterns = Vec::new();

    for pat in patterns {
        if matched.len() >= MAX_INCLUDE_MATCHES {
            break;
        }
        if pat.contains('*') || pat.contains('?') {
            glob_patterns.push(pat.as_str());
            continue;
        }
        if !is_safe_relative_asset_path(pat) {
            continue;
        }
        let candidate = repo_dir.join(pat);
        let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            if !matched.contains(pat) {
                matched.push(pat.clone());
            }
        } else if meta.is_dir() {
            collect_worktree_dir_files(
                repo_dir,
                canon_repo,
                &candidate,
                0,
                4,
                MAX_INCLUDE_MATCHES,
                &mut matched,
                None,
            );
        }
    }

    if !glob_patterns.is_empty() && matched.len() < MAX_INCLUDE_MATCHES {
        collect_worktree_dir_files(
            repo_dir,
            canon_repo,
            repo_dir,
            0,
            4,
            MAX_INCLUDE_MATCHES,
            &mut matched,
            Some(&glob_patterns),
        );
    }
    matched
}

#[allow(clippy::too_many_arguments)]
fn collect_worktree_dir_files(
    repo_dir: &Path,
    canon_repo: &Path,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    limit: usize,
    out: &mut Vec<String>,
    globs: Option<&[&str]>,
) {
    if depth > max_depth || out.len() >= limit {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= limit {
            break;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            ".git"
                | ".worktrees"
                | "worktrees"
                | "node_modules"
                | "target"
                | ".next"
                | "dist"
                | "build"
        ) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            // Never traverse or copy nested Git checkouts / linked worktrees (Codex 26.1201).
            if path.join(".git").exists() {
                continue;
            }
            collect_worktree_dir_files(
                repo_dir,
                canon_repo,
                &path,
                depth + 1,
                max_depth,
                limit,
                out,
                globs,
            );
        } else if meta.is_file() {
            let Ok(canon) = std::fs::canonicalize(&path) else {
                continue;
            };
            if !canon.starts_with(canon_repo) {
                continue;
            }
            if let Ok(rel) = path.strip_prefix(repo_dir) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                let keep = match globs {
                    None => true,
                    Some(pats) => pats
                        .iter()
                        .any(|pat| worktreeinclude_pattern_matches_rel(pat, &rel_str)),
                };
                if keep && !out.contains(&rel_str) {
                    out.push(rel_str);
                }
            }
        }
    }
}

/// Copies gitignored local `.env*` files, `.worktreeinclude` entries, and optional `.codex/worktree.json` assets into a fresh worktree.
pub fn hydrate_worktree_environment(repo_dir: &Path, worktree_dir: &Path) -> WorktreeHydrateReport {
    const MAX_HYDRATE_FILE_BYTES: u64 = 16 * 1024 * 1024;
    let mut report = WorktreeHydrateReport::default();
    let cfg_path = repo_dir.join(".codex").join("worktree.json");
    let custom: WorktreeHydrateConfig =
        cnx_protocol::paths::read_contained_utf8(repo_dir, &cfg_path, 256 * 1024)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
    let include_path = repo_dir.join(".worktreeinclude");
    let include_patterns: Vec<String> =
        cnx_protocol::paths::read_contained_utf8(repo_dir, &include_path, 128 * 1024)
            .map(|raw| parse_worktreeinclude(&raw))
            .unwrap_or_default();
    let Ok(canon_repo) = std::fs::canonicalize(repo_dir) else {
        return report;
    };
    let Ok(canon_worktree) = std::fs::canonicalize(worktree_dir) else {
        return report;
    };

    let mut copy_list: Vec<String> = vec![
        ".env".into(),
        ".env.local".into(),
        ".env.development".into(),
        ".env.test".into(),
        "AGENTS.override.md".into(),
    ];
    for item in custom.copy_files {
        let t = item.trim().to_string();
        if !t.is_empty() && !copy_list.contains(&t) {
            copy_list.push(t);
        }
    }
    if !include_patterns.is_empty() {
        for matched in expand_worktreeinclude_patterns(repo_dir, &canon_repo, &include_patterns) {
            if !copy_list.contains(&matched) {
                copy_list.push(matched);
            }
        }
    }

    for rel in copy_list {
        if !is_safe_relative_asset_path(&rel) {
            continue;
        }
        let src = repo_dir.join(&rel);
        let Ok(src_meta) = std::fs::symlink_metadata(&src) else {
            continue;
        };
        if src_meta.file_type().is_symlink()
            || !src_meta.is_file()
            || src_meta.len() > MAX_HYDRATE_FILE_BYTES
        {
            continue;
        }
        let Ok(canon_src) = std::fs::canonicalize(&src) else {
            continue;
        };
        if !canon_src.starts_with(&canon_repo) {
            continue;
        }
        let dst = canon_worktree.join(&rel);
        if std::fs::symlink_metadata(&dst).is_ok() {
            continue;
        }
        if let Some(parent) = dst.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                continue;
            }
            if !std::fs::canonicalize(parent)
                .map(|p| p.starts_with(&canon_worktree))
                .unwrap_or(false)
            {
                continue;
            }
        }
        if std::fs::copy(&canon_src, &dst).is_ok() {
            report.copied.push(rel);
        }
    }

    for rel in custom.symlink_paths {
        let t = rel.trim();
        if !is_safe_relative_asset_path(t) {
            continue;
        }
        let src = repo_dir.join(t);
        let Ok(canon_src) = std::fs::canonicalize(&src) else {
            continue;
        };
        if !canon_src.starts_with(&canon_repo) {
            continue;
        }
        let dst = canon_worktree.join(t);
        if std::fs::symlink_metadata(&dst).is_ok() {
            continue;
        }
        if let Some(parent) = dst.parent() {
            let _ = std::fs::create_dir_all(parent);
            if !std::fs::canonicalize(parent)
                .map(|p| p.starts_with(&canon_worktree))
                .unwrap_or(false)
            {
                continue;
            }
        }
        #[cfg(unix)]
        let ok = std::os::unix::fs::symlink(&canon_src, &dst).is_ok();
        #[cfg(windows)]
        let ok = if canon_src.is_dir() {
            std::os::windows::fs::symlink_dir(&canon_src, &dst).is_ok()
        } else {
            std::os::windows::fs::symlink_file(&canon_src, &dst).is_ok()
        };
        #[cfg(not(any(unix, windows)))]
        let ok = false;
        if ok {
            report.symlinked.push(t.to_string());
        }
    }
    report
}

pub(crate) struct BoundedCmdOutput {
    pub status: std::process::ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    #[allow(dead_code)]
    pub stderr_truncated: bool,
}

fn spawn_sync_pipe_drain<R: std::io::Read + Send + 'static>(
    pipe: Option<R>,
    limit: usize,
) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut truncated = false;
        if let Some(mut p) = pipe {
            let mut buf = [0u8; 8192];
            while let Ok(n) = p.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if out.len() < limit {
                    let keep = n.min(limit - out.len());
                    out.extend_from_slice(&buf[..keep]);
                    if keep < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
        }
        (out, truncated)
    })
}

pub(crate) fn run_cmd_bounded(
    cmd: &mut Command,
    label: &str,
    stdin_bytes: Option<&[u8]>,
    timeout: std::time::Duration,
    max_stdout: usize,
    max_stderr: usize,
) -> Result<BoundedCmdOutput> {
    cnx_protocol::process::hide_std_console_window(cmd);
    cmd.stdin(if stdin_bytes.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to start {label}"))?;
    let stdin_pipe = child.stdin.take();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let write_h = stdin_bytes.map(|bytes| {
        let owned = bytes.to_vec();
        std::thread::spawn(move || {
            if let Some(mut p) = stdin_pipe {
                let _ = p.write_all(&owned);
                drop(p);
            }
        })
    });
    let out_h = spawn_sync_pipe_drain(stdout_pipe, max_stdout);
    let err_h = spawn_sync_pipe_drain(stderr_pipe, max_stderr);
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if started.elapsed() >= timeout {
            #[cfg(unix)]
            {
                let pid = child.id();
                if pid > 0 {
                    unsafe {
                        libc::kill(-(pid as i32), libc::SIGKILL);
                    }
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = write_h {
                let _ = h.join();
            }
            let _ = out_h.join();
            let _ = err_h.join();
            bail!("{label} timed out after {:.0}s", timeout.as_secs_f32());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    if let Some(h) = write_h {
        let _ = h.join();
    }
    let (stdout, stdout_truncated) = out_h.join().unwrap_or_default();
    let (stderr, stderr_truncated) = err_h.join().unwrap_or_default();
    Ok(BoundedCmdOutput {
        status,
        stdout,
        stderr,
        stdout_truncated,
        stderr_truncated,
    })
}

pub fn run_worktree_setup_script(repo_dir: &Path, worktree_dir: &Path) -> Result<Option<String>> {
    let Some(script) = find_worktree_setup_script(repo_dir) else {
        if let Some(inline_setup) = read_environment_toml_setup_command(repo_dir) {
            #[cfg(windows)]
            let mut cmd = {
                let mut c = Command::new("cmd");
                cnx_protocol::process::hide_std_console_window(&mut c);
                c.arg("/C").arg(&inline_setup);
                c
            };
            #[cfg(not(windows))]
            let mut cmd = {
                let mut c = Command::new("sh");
                cnx_protocol::process::hide_std_console_window(&mut c);
                c.arg("-c").arg(&inline_setup);
                c
            };
            cmd.current_dir(worktree_dir)
                .env("CODEX_REPO_ROOT", repo_dir)
                .env("CODEX_WORKTREE_DIR", worktree_dir);
            let output = run_cmd_bounded(
                &mut cmd,
                "worktree .codex/environment.toml setup",
                None,
                std::time::Duration::from_secs(60),
                256 * 1024,
                128 * 1024,
            )?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                bail!(".codex/environment.toml setup command failed: {stderr}");
            }
            return Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()));
        }
        return Ok(None);
    };
    let mut cmd = Command::new("sh");
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.arg(&script)
        .current_dir(worktree_dir)
        .env("CODEX_REPO_ROOT", repo_dir)
        .env("CODEX_WORKTREE_DIR", worktree_dir);
    let output = run_cmd_bounded(
        &mut cmd,
        &format!("worktree setup script {}", script.display()),
        None,
        std::time::Duration::from_secs(60),
        256 * 1024,
        128 * 1024,
    )
    .with_context(|| {
        format!(
            "Failed to execute worktree setup script {}",
            script.display()
        )
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!(
            "Worktree setup script {} failed: {stderr}",
            script.display()
        );
    }
    Ok(Some(
        String::from_utf8_lossy(&output.stdout).trim().to_string(),
    ))
}

fn run_git_raw(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    const MAX_GIT_RAW_BYTES: usize = 16 * 1024 * 1024;
    let mut cmd = Command::new("git");
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0");
    let output = run_cmd_bounded(
        &mut cmd,
        &format!("git {}", args.join(" ")),
        None,
        std::time::Duration::from_secs(60),
        MAX_GIT_RAW_BYTES,
        128 * 1024,
    )
    .with_context(|| format!("Failed to execute git {:?} in {}", args, dir.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        bail!("git {} failed: {}", args.join(" "), detail);
    }
    anyhow::ensure!(
        !output.stdout_truncated,
        "git {} output exceeded 16 MiB limit",
        args.join(" ")
    );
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

fn validate_git_branch_arg(raw: &str) -> Result<&str> {
    let trimmed = raw.trim();
    anyhow::ensure!(
        !trimmed.is_empty()
            && !trimmed.starts_with('-')
            && !trimmed.contains('\0')
            && !trimmed.chars().any(char::is_whitespace)
            && !trimmed.contains(".."),
        "Invalid branch name: {raw}"
    );
    Ok(trimmed)
}

pub fn checkout_branch(dir: &Path, branch: &str) -> Result<()> {
    let trimmed = validate_git_branch_arg(branch)?;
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
        || run_git(
            &root,
            &["show-ref", "--verify", &format!("refs/heads/{branch}")],
        )
        .is_ok()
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
    let mut last_err = None;
    for attempt in 0..6u64 {
        match run_git(&root, &["worktree", "add", "-b", &branch, wt_str, "HEAD"]) {
            Ok(_) => {
                last_err = None;
                break;
            }
            Err(err) => {
                let msg = format!("{err:#}");
                if attempt < 5
                    && (msg.contains(".lock")
                        || msg.contains("cannot lock ref")
                        || msg.contains("File exists"))
                {
                    std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
                    last_err = Some(err);
                    continue;
                }
                return Err(err);
            }
        }
    }
    if let Some(err) = last_err {
        return Err(err);
    }
    let canonical = std::fs::canonicalize(&wt_path).unwrap_or(wt_path);
    let _ = hydrate_worktree_environment(&root, &canonical);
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
        .filter(|rel| {
            !rel.split('/')
                .any(|seg| matches!(seg, ".worktrees" | "worktrees" | ".git"))
                && !root
                    .join(rel)
                    .parent()
                    .is_some_and(|p| p != root && p.join(".git").exists())
        })
        .collect();

    let info = create_thread_worktree(&root, label)?;

    if !tracked_patch.is_empty() {
        let mut cmd = Command::new("git");
        cnx_protocol::process::hide_std_console_window(&mut cmd);
        cmd.args(["apply", "--whitespace=nowarn", "-"])
            .current_dir(&info.path)
            .env("GIT_TERMINAL_PROMPT", "0");
        let out = run_cmd_bounded(
            &mut cmd,
            "git apply (worktree handoff)",
            Some(&tracked_patch),
            std::time::Duration::from_secs(30),
            64 * 1024,
            128 * 1024,
        )
        .context("Failed to execute git apply for worktree handoff")?;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalHandoffResult {
    pub worktree: WorktreeInfo,
    pub transferred_tracked_bytes: usize,
    pub transferred_untracked_files: usize,
    pub local_cleaned: bool,
    pub backup_stash_ref: Option<String>,
}

/// Transfers uncommitted local changes (tracked diff + untracked files) from the
/// current checkout into a fresh isolated Worktree, optionally stashing local
/// changes so the primary checkout returns clean while keeping a recoverable backup.
pub fn handoff_local_changes_to_worktree(
    repo_dir: &Path,
    label: &str,
    clean_local: bool,
) -> Result<LocalHandoffResult> {
    if !is_git_repo(repo_dir) {
        bail!("Not a Git repository: {}", repo_dir.display());
    }
    let root = repo_root(repo_dir)?;
    let tracked_patch = run_git_raw(&root, &["diff", "--binary", "HEAD"]).unwrap_or_default();
    let untracked_raw = run_git_raw(&root, &["ls-files", "--others", "--exclude-standard", "-z"])
        .unwrap_or_default();
    let untracked_count = untracked_raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .count();

    if tracked_patch.is_empty() && untracked_count == 0 {
        bail!("No local uncommitted changes to hand off to a worktree");
    }

    let worktree = create_worktree_with_local_changes(&root, label)?;
    let mut local_cleaned = false;
    let mut backup_stash_ref = None;

    if clean_local {
        let stash_msg = format!("codex-native handoff backup {}", worktree.branch);
        run_git(
            &root,
            &["stash", "push", "--include-untracked", "-m", &stash_msg],
        )?;
        local_cleaned = true;
        backup_stash_ref = run_git(&root, &["rev-parse", "--short", "stash@{0}"]).ok();
    }

    Ok(LocalHandoffResult {
        worktree,
        transferred_tracked_bytes: tracked_patch.len(),
        transferred_untracked_files: untracked_count,
        local_cleaned,
        backup_stash_ref,
    })
}

/// Rebases the worktree branch onto `base_branch`, automatically aborting cleanly if conflicts arise.
fn run_git_bounded_with_timeout(
    worktree_dir: &Path,
    args: &[&str],
    timeout: std::time::Duration,
    max_bytes: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>)> {
    let mut cmd = Command::new("git");
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.args(args)
        .current_dir(worktree_dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true");
    let out = run_cmd_bounded(
        &mut cmd,
        &format!("git {}", args.join(" ")),
        None,
        timeout,
        max_bytes,
        max_bytes,
    )?;
    Ok((out.status, out.stdout, out.stderr))
}

pub fn rebase_worktree_onto_base(worktree_dir: &Path, base_branch: &str) -> Result<String> {
    let base = validate_git_branch_arg(base_branch)?;
    if !worktree_dir.exists() {
        bail!(
            "Worktree directory does not exist: {}",
            worktree_dir.display()
        );
    }
    if worktree_has_changes(worktree_dir)? {
        bail!("Worktree has uncommitted changes; commit or stash before rebasing onto {base}");
    }
    match run_git_bounded_with_timeout(
        worktree_dir,
        &["rebase", base],
        std::time::Duration::from_secs(60),
        128 * 1024,
    ) {
        Ok((status, stdout_b, _stderr_b)) if status.success() => {
            let stdout = String::from_utf8_lossy(&stdout_b).trim().to_string();
            Ok(if stdout.is_empty() {
                format!("Rebased cleanly onto {base}")
            } else {
                stdout
            })
        }
        Ok((_, stdout_b, stderr_b)) => {
            let _ = run_git_bounded_with_timeout(
                worktree_dir,
                &["rebase", "--abort"],
                std::time::Duration::from_secs(10),
                64 * 1024,
            );
            let stderr = String::from_utf8_lossy(&stderr_b).trim().to_string();
            let stdout = String::from_utf8_lossy(&stdout_b).trim().to_string();
            let detail = if !stderr.is_empty() { stderr } else { stdout };
            bail!("Rebase onto {base_branch} hit conflicts and was aborted cleanly: {detail}");
        }
        Err(err) => {
            let _ = run_git_bounded_with_timeout(
                worktree_dir,
                &["rebase", "--abort"],
                std::time::Duration::from_secs(10),
                64 * 1024,
            );
            Err(err).context("Failed to complete git rebase")
        }
    }
}

pub fn worktree_has_changes(worktree_dir: &Path) -> Result<bool> {
    let status = run_git(worktree_dir, &["status", "--porcelain"])?;
    Ok(!status.is_empty())
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ArenaApplyOutcome {
    pub clean_applied: bool,
    pub applied_files: usize,
    pub conflicted_files: Vec<String>,
    pub summary: String,
}

/// Converts a detached-HEAD or auto-slugged worktree checkout into a named local branch
/// after validating `git check-ref-format --branch`, preserving all uncommitted working edits.
pub fn promote_detached_worktree_to_branch(
    worktree_dir: &Path,
    branch_name: &str,
) -> Result<String> {
    let clean = branch_name.trim();
    if clean.is_empty() || clean.starts_with('-') {
        bail!("Invalid target branch name");
    }
    if !worktree_dir.exists() {
        bail!(
            "Worktree directory does not exist: {}",
            worktree_dir.display()
        );
    }
    run_git(worktree_dir, &["check-ref-format", "--branch", clean])
        .with_context(|| format!("Invalid Git branch name `{clean}`"))?;
    run_git(worktree_dir, &["checkout", "-b", clean])
        .with_context(|| format!("Failed to promote worktree to branch `{clean}`"))?;
    Ok(clean.to_string())
}

/// Applies a candidate worktree's changes onto `base_dir`, falling back to 3-way conflict
/// detection so conflicted file paths can be routed directly into the Review Conflict Resolver.
pub fn apply_worktree_with_conflict_detection(
    worktree_dir: &Path,
    base_dir: &Path,
    base_branch: &str,
) -> Result<ArenaApplyOutcome> {
    match apply_worktree_to_base(worktree_dir, base_dir, base_branch) {
        Ok(res) => Ok(ArenaApplyOutcome {
            clean_applied: true,
            applied_files: res.applied_files,
            conflicted_files: Vec::new(),
            summary: format!("Cleanly applied {} file(s)", res.applied_files),
        }),
        Err(first_err) => {
            let patch =
                run_git_raw(worktree_dir, &["diff", "--binary", base_branch]).unwrap_or_default();
            if !patch.is_empty() {
                let mut cmd3 = Command::new("git");
                cnx_protocol::process::hide_std_console_window(&mut cmd3);
                cmd3.args(["apply", "--3way", "--whitespace=nowarn", "-"])
                    .current_dir(base_dir)
                    .env("GIT_TERMINAL_PROMPT", "0");
                let _ = run_cmd_bounded(
                    &mut cmd3,
                    "git apply --3way (arena conflict handoff)",
                    Some(&patch),
                    std::time::Duration::from_secs(30),
                    64 * 1024,
                    128 * 1024,
                );
            }
            let status_out =
                run_git(base_dir, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
            let mut conflicted_files: Vec<String> = status_out
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            if conflicted_files.is_empty() {
                let changed = run_git(worktree_dir, &["diff", "--name-only", base_branch])
                    .unwrap_or_default();
                conflicted_files = changed
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            Ok(ArenaApplyOutcome {
                clean_applied: false,
                applied_files: 0,
                summary: format!(
                    "Patch conflicted across {} file(s): {first_err:#}",
                    conflicted_files.len()
                ),
                conflicted_files,
            })
        }
    }
}

pub fn apply_worktree_to_base(
    worktree_dir: &Path,
    base_dir: &Path,
    base_branch: &str,
) -> Result<WorktreeApplyResult> {
    if !worktree_dir.exists() {
        bail!(
            "Worktree directory does not exist: {}",
            worktree_dir.display()
        );
    }
    // Do not create implicit snapshot commits or stage tracked files. Mark new
    // untracked files intent-to-add in the isolated worktree index so they are
    // included in the patch diff without committing anything.
    let committed_in_worktree = false;
    if worktree_has_changes(worktree_dir)? {
        let untracked = run_git_raw(
            worktree_dir,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )?;
        for raw in untracked.split(|b| *b == 0).filter(|s| !s.is_empty()) {
            let rel = String::from_utf8_lossy(raw).into_owned();
            if is_safe_relative_asset_path(&rel) {
                run_git(worktree_dir, &["add", "-N", "--", &rel])?;
            }
        }
    }

    let changed_files = run_git(worktree_dir, &["diff", "--name-only", base_branch])?;
    let applied_files = changed_files
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .count();
    let patch = run_git_raw(worktree_dir, &["diff", "--binary", base_branch])?;
    let patch_bytes = patch.len();
    if patch.is_empty() {
        return Ok(WorktreeApplyResult {
            applied_files: 0,
            patch_bytes: 0,
            committed_in_worktree,
        });
    }

    let mut apply_cmd = Command::new("git");
    cnx_protocol::process::hide_std_console_window(&mut apply_cmd);
    apply_cmd
        .args(["apply", "--whitespace=nowarn", "-"])
        .current_dir(base_dir)
        .env("GIT_TERMINAL_PROMPT", "0");
    let output = run_cmd_bounded(
        &mut apply_cmd,
        "git apply (worktree patch)",
        Some(&patch),
        std::time::Duration::from_secs(30),
        64 * 1024,
        128 * 1024,
    )
    .context("Failed running git apply")?;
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
            summary: format!(
                "Applied {} file(s) as patch onto {base_branch}",
                res.applied_files
            ),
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
    let changed_files = run_git(
        worktree_dir,
        &["diff", "--name-only", &format!("{base_branch}..HEAD")],
    )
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

    let mut merge_cmd = Command::new("git");
    cnx_protocol::process::hide_std_console_window(&mut merge_cmd);
    merge_cmd
        .args([
            "-c",
            "user.name=Codex Native",
            "-c",
            "user.email=codex-native@local",
        ])
        .args(&merge_args)
        .current_dir(base_dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true");
    let merge_out = run_cmd_bounded(
        &mut merge_cmd,
        "git merge (worktree)",
        None,
        std::time::Duration::from_secs(60),
        256 * 1024,
        128 * 1024,
    )
    .context("Failed running git merge")?;

    if !merge_out.status.success() {
        let unmerged =
            run_git(base_dir, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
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
                summary: format!(
                    "Merge conflicts detected when merging {branch} into {base_branch}"
                ),
            });
        }
        let stderr = String::from_utf8_lossy(&merge_out.stderr)
            .trim()
            .to_string();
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
    let merged_raw = run_git(
        repo_dir,
        &["branch", "--format=%(refname:short)", "--merged", "HEAD"],
    )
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
            let merged_into_base =
                !is_main && !branch.is_empty() && merged_set.contains(branch.as_str());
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
            if remove_thread_worktree(repo_dir, &entry.path, branch_opt, entry.merged_into_base)
                .is_ok()
            {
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
        validate_git_branch_arg(base_branch)?
    };
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let (ahead_of_base, behind_base) = if !entry.is_main && entry.path.exists() {
            let range = format!("{base}...HEAD");
            run_git(
                &entry.path,
                &["rev-list", "--left-right", "--count", &range],
            )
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

/// Checks whether a newly created or restored Git worktree appears completely checked out.
/// Returns a human-readable warning string when the checkout looks incomplete so callers can
/// warn the user while keeping the previous good snapshot (Codex 26.1209).
pub fn verify_worktree_checkout_complete(wt_path: &Path) -> Option<String> {
    if !wt_path.exists() {
        return Some(format!("Worktree directory missing: {}", wt_path.display()));
    }
    if !wt_path.join(".git").exists() {
        return Some(format!(
            "Worktree metadata (.git) missing in {}",
            wt_path.display()
        ));
    }
    if run_git(wt_path, &["rev-parse", "--verify", "HEAD"]).is_err() {
        return Some("Worktree HEAD revision could not be verified".into());
    }
    let tracked_head = run_git(wt_path, &["ls-tree", "-r", "--name-only", "HEAD"])
        .ok()
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0);
    if tracked_head > 0 {
        let non_git_entries = std::fs::read_dir(wt_path)
            .ok()
            .map(|it| {
                it.flatten()
                    .filter(|e| e.file_name().to_string_lossy() != ".git")
                    .count()
            })
            .unwrap_or(0);
        if non_git_entries == 0 {
            return Some(
                "Worktree checkout appears incomplete (0 checked-out files despite tracked HEAD)"
                    .into(),
            );
        }
    }
    None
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
        validate_git_branch_arg(base_branch)?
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
        if entry.is_prunable || (item.dirty_files == 0 && (entry.merged_into_base || aged_out)) {
            let branch_opt = (!entry.branch.is_empty()).then_some(entry.branch.as_str());
            if remove_thread_worktree(repo_dir, &entry.path, branch_opt, entry.merged_into_base)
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
    let _ = hydrate_worktree_environment(repo_dir, &dest);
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
    if let Ok(meta) = std::fs::symlink_metadata(worktree_dir) {
        anyhow::ensure!(
            !meta.file_type().is_symlink(),
            "Refusing to remove symlinked worktree path: {}",
            worktree_dir.display()
        );
        let wt_str = worktree_dir
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Worktree path is not valid UTF-8"))?;
        if run_git(repo_dir, &["worktree", "remove", "--force", wt_str]).is_err() {
            let canon_repo =
                std::fs::canonicalize(repo_dir).unwrap_or_else(|_| repo_dir.to_path_buf());
            let canon_wt = std::fs::canonicalize(worktree_dir)?;
            let wt_root = default_worktrees_root(&canon_repo);
            let canon_wt_root = std::fs::canonicalize(&wt_root).unwrap_or(wt_root);
            let is_worktree_gitlink = canon_wt.join(".git").is_file();
            let under_wt_root = canon_wt != canon_wt_root && canon_wt.starts_with(&canon_wt_root);
            anyhow::ensure!(
                canon_wt != canon_repo
                    && !canon_repo.starts_with(&canon_wt)
                    && (under_wt_root || is_worktree_gitlink),
                "Refusing fallback deletion of non-worktree directory: {}",
                worktree_dir.display()
            );
            std::fs::remove_dir_all(&canon_wt)?;
            let _ = run_git(repo_dir, &["worktree", "prune"]);
        }
    } else if is_git_repo(repo_dir) {
        let _ = run_git(repo_dir, &["worktree", "prune"]);
    }

    if delete_branch {
        if let Some(branch_name) = branch.map(str::trim).filter(|b| !b.is_empty()) {
            let safe_branch = validate_git_branch_arg(branch_name)?;
            let _ = run_git(repo_dir, &["branch", "-D", safe_branch]);
        }
    }
    Ok(())
}

// ── Official `.codex/environment.toml` Local Environments & Top-Bar Actions ──

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalEnvironmentAction {
    pub id: String,
    pub label: String,
    pub command: String,
    #[serde(default)]
    pub icon: String,
}

pub const MAX_MANAGED_WORKTREES: usize = 15;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalEnvironmentConfig {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub setup: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub setup_macos: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub setup_linux: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub setup_windows: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<LocalEnvironmentAction>,
}

/// Loads `.codex/environment.toml` (or `.codex/environment.json`) for visual editing,
/// falling back to zero-config detected actions when no explicit actions are saved yet.
pub fn load_local_environment_config(workspace_dir: &Path) -> LocalEnvironmentConfig {
    let toml_path = workspace_dir.join(".codex").join("environment.toml");
    if let Ok(raw) = std::fs::read_to_string(&toml_path) {
        if let Ok(parsed) = toml::from_str::<RawEnvironmentToml>(&raw) {
            let mut actions: Vec<LocalEnvironmentAction> = parsed
                .actions
                .into_iter()
                .enumerate()
                .filter(|(_, a)| !a.label.trim().is_empty() && !a.command.trim().is_empty())
                .map(|(idx, a)| LocalEnvironmentAction {
                    id: a.id.unwrap_or_else(|| format!("env-act-{idx}")),
                    label: a.label.trim().to_string(),
                    command: a.command.trim().to_string(),
                    icon: a.icon.unwrap_or_else(|| "run".into()),
                })
                .collect();
            if actions.is_empty() {
                actions = load_or_detect_local_environment_actions(workspace_dir);
            }
            return LocalEnvironmentConfig {
                setup: parsed.setup.unwrap_or_default().trim().to_string(),
                setup_macos: parsed.setup_macos.unwrap_or_default().trim().to_string(),
                setup_linux: parsed.setup_linux.unwrap_or_default().trim().to_string(),
                setup_windows: parsed.setup_windows.unwrap_or_default().trim().to_string(),
                actions,
            };
        }
    }
    LocalEnvironmentConfig {
        actions: load_or_detect_local_environment_actions(workspace_dir),
        ..Default::default()
    }
}

/// Saves a structured `LocalEnvironmentConfig` to `<workspace>/.codex/environment.toml`.
pub fn save_local_environment_config(
    workspace_dir: &Path,
    cfg: &LocalEnvironmentConfig,
) -> Result<PathBuf> {
    let cleaned = LocalEnvironmentConfig {
        setup: cfg.setup.trim().to_string(),
        setup_macos: cfg.setup_macos.trim().to_string(),
        setup_linux: cfg.setup_linux.trim().to_string(),
        setup_windows: cfg.setup_windows.trim().to_string(),
        actions: cfg
            .actions
            .iter()
            .enumerate()
            .filter(|(_, a)| !a.label.trim().is_empty() && !a.command.trim().is_empty())
            .map(|(idx, a)| LocalEnvironmentAction {
                id: if a.id.trim().is_empty() {
                    format!("env-act-{idx}")
                } else {
                    a.id.trim().to_string()
                },
                label: a.label.trim().to_string(),
                command: a.command.trim().to_string(),
                icon: if a.icon.trim().is_empty() {
                    "run".into()
                } else {
                    a.icon.trim().to_string()
                },
            })
            .collect(),
    };
    let raw = toml::to_string_pretty(&cleaned)
        .context("Failed to serialize LocalEnvironmentConfig as TOML")?;
    let path = workspace_dir.join(".codex").join("environment.toml");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, raw).with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(path)
}

#[derive(Debug, Clone, Default, Deserialize)]
struct RawEnvironmentToml {
    #[serde(default)]
    setup: Option<String>,
    #[serde(default)]
    setup_macos: Option<String>,
    #[serde(default)]
    setup_linux: Option<String>,
    #[serde(default)]
    setup_windows: Option<String>,
    #[serde(default)]
    actions: Vec<RawEnvironmentAction>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct RawEnvironmentAction {
    #[serde(default)]
    id: Option<String>,
    label: String,
    command: String,
    #[serde(default)]
    icon: Option<String>,
}

/// Resolves the effective setup script from `.codex/environment.toml`, preferring
/// OS-specific overrides (`setup_macos`, `setup_linux`, `setup_windows`) over `setup`.
pub fn resolve_environment_setup_for_os(raw_toml: &str, target_os: &str) -> Option<String> {
    let parsed: RawEnvironmentToml = toml::from_str(raw_toml).ok()?;
    let os_override = match target_os {
        "macos" => parsed.setup_macos,
        "linux" => parsed.setup_linux,
        "windows" => parsed.setup_windows,
        _ => None,
    };
    os_override
        .and_then(|s| {
            let trimmed = s.trim().to_string();
            (!trimmed.is_empty()).then_some(trimmed)
        })
        .or_else(|| {
            parsed
                .setup
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
}

/// Reads optional per-OS or default `setup` command from `.codex/environment.toml` when present.
pub fn read_environment_toml_setup_command(repo_dir: &Path) -> Option<String> {
    let path = repo_dir.join(".codex").join("environment.toml");
    let raw = std::fs::read_to_string(path).ok()?;
    resolve_environment_setup_for_os(&raw, std::env::consts::OS)
}

/// Loads top-bar actions (`Run`, `Test`, etc.) from `.codex/environment.toml` (or `.codex/environment.json`),
/// falling back to zero-config detection from `Cargo.toml`, `package.json`, `pyproject.toml`, or `go.mod`.
pub fn load_or_detect_local_environment_actions(
    workspace_dir: &Path,
) -> Vec<LocalEnvironmentAction> {
    let toml_path = workspace_dir.join(".codex").join("environment.toml");
    if let Ok(raw) = std::fs::read_to_string(&toml_path) {
        if let Ok(parsed) = toml::from_str::<RawEnvironmentToml>(&raw) {
            let configured: Vec<LocalEnvironmentAction> = parsed
                .actions
                .into_iter()
                .enumerate()
                .filter(|(_, a)| !a.label.trim().is_empty() && !a.command.trim().is_empty())
                .take(4)
                .map(|(idx, a)| LocalEnvironmentAction {
                    id: a.id.unwrap_or_else(|| format!("env-act-{idx}")),
                    label: a.label.trim().to_string(),
                    command: a.command.trim().to_string(),
                    icon: a.icon.unwrap_or_else(|| "run".into()),
                })
                .collect();
            if !configured.is_empty() {
                return configured;
            }
        }
    }

    let json_path = workspace_dir.join(".codex").join("environment.json");
    if let Ok(raw) = std::fs::read_to_string(&json_path) {
        if let Ok(parsed) = serde_json::from_str::<RawEnvironmentToml>(&raw) {
            let configured: Vec<LocalEnvironmentAction> = parsed
                .actions
                .into_iter()
                .enumerate()
                .filter(|(_, a)| !a.label.trim().is_empty() && !a.command.trim().is_empty())
                .take(4)
                .map(|(idx, a)| LocalEnvironmentAction {
                    id: a.id.unwrap_or_else(|| format!("env-act-{idx}")),
                    label: a.label.trim().to_string(),
                    command: a.command.trim().to_string(),
                    icon: a.icon.unwrap_or_else(|| "run".into()),
                })
                .collect();
            if !configured.is_empty() {
                return configured;
            }
        }
    }

    if workspace_dir.join("Cargo.toml").is_file() {
        return vec![
            LocalEnvironmentAction {
                id: "cargo-check".into(),
                label: "Check".into(),
                command: "cargo check".into(),
                icon: "run".into(),
            },
            LocalEnvironmentAction {
                id: "cargo-test".into(),
                label: "Test".into(),
                command: "cargo test".into(),
                icon: "test".into(),
            },
        ];
    }

    let pkg_json = workspace_dir.join("package.json");
    if let Ok(raw) = std::fs::read_to_string(&pkg_json) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            let runner = if workspace_dir.join("pnpm-lock.yaml").is_file() {
                "pnpm"
            } else if workspace_dir.join("bun.lockb").is_file()
                || workspace_dir.join("bun.lock").is_file()
            {
                "bun"
            } else if workspace_dir.join("yarn.lock").is_file() {
                "yarn"
            } else {
                "npm"
            };
            let mut acts = Vec::new();
            if let Some(scripts) = val.get("scripts").and_then(|s| s.as_object()) {
                if scripts.contains_key("dev") {
                    acts.push(LocalEnvironmentAction {
                        id: "pkg-dev".into(),
                        label: "Run".into(),
                        command: format!("{runner} run dev"),
                        icon: "run".into(),
                    });
                } else if scripts.contains_key("start") {
                    acts.push(LocalEnvironmentAction {
                        id: "pkg-start".into(),
                        label: "Run".into(),
                        command: format!("{runner} start"),
                        icon: "run".into(),
                    });
                }
                if scripts.contains_key("test") {
                    acts.push(LocalEnvironmentAction {
                        id: "pkg-test".into(),
                        label: "Test".into(),
                        command: format!("{runner} test"),
                        icon: "test".into(),
                    });
                }
            }
            if !acts.is_empty() {
                return acts;
            }
        }
    }

    if workspace_dir.join("go.mod").is_file() {
        return vec![LocalEnvironmentAction {
            id: "go-test".into(),
            label: "Test".into(),
            command: "go test ./...".into(),
            icon: "test".into(),
        }];
    }

    if workspace_dir.join("pyproject.toml").is_file() || workspace_dir.join("pytest.ini").is_file()
    {
        return vec![LocalEnvironmentAction {
            id: "py-test".into(),
            label: "Test".into(),
            command: "pytest".into(),
            icon: "test".into(),
        }];
    }

    Vec::new()
}

// ── Official Detached-HEAD Managed Worktree, Bi-Directional Handoff & 15-Worktree Snapshot GC ──

/// Creates an managed desktop managed worktree in `--detach` HEAD mode
/// (avoiding local branch clutter until the user clicks `Create branch here`).
pub fn create_detached_thread_worktree(repo_dir: &Path, session_id: &str) -> Result<WorktreeInfo> {
    let root = repo_root(repo_dir)?;
    let worktrees_root = default_worktrees_root(&root);
    create_detached_thread_worktree_in(&root, session_id, &worktrees_root)
}

pub fn create_detached_thread_worktree_in(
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

    let mut wt_path = worktrees_root.join(format!("wt-{slug}"));
    if wt_path.exists() {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        wt_path = worktrees_root.join(format!("wt-{slug}-{ts}"));
    }
    let wt_str = wt_path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Worktree path is not valid UTF-8"))?;
    run_git(&root, &["worktree", "add", "--detach", wt_str, "HEAD"])?;
    let canonical = std::fs::canonicalize(&wt_path).unwrap_or(wt_path);
    let _ = hydrate_worktree_environment(&root, &canonical);
    Ok(WorktreeInfo {
        path: canonical,
        branch: String::new(),
        base_branch,
    })
}

/// Promotes a detached-HEAD worktree onto a newly created named Git branch (`Create branch here`).
pub fn create_branch_in_worktree(worktree_dir: &Path, branch_name: &str) -> Result<String> {
    let safe = validate_git_branch_arg(branch_name)?;
    run_git(worktree_dir, &["checkout", "-b", safe])?;
    Ok(safe.to_string())
}

/// Reverse Handoff (`Worktree -> Local`): transfers uncommitted tracked edits + untracked files
/// from `worktree_dir` back onto the primary `repo_dir` checkout, and optionally removes the worktree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeHandoffPreflight {
    pub modified_tracked_files: Vec<String>,
    pub untracked_files: Vec<String>,
    pub ignored_untransferred_files: Vec<String>,
    pub conflicting_target_files: Vec<String>,
    pub clean_apply_possible: bool,
    pub check_error: Option<String>,
}

impl WorktreeHandoffPreflight {
    pub fn total_transfer_files(&self) -> usize {
        self.modified_tracked_files.len() + self.untracked_files.len()
    }
}

/// Runs a non-destructive dry-run preflight before transferring uncommitted changes
/// between a Local checkout and a managed Worktree (in either direction).
pub fn preview_worktree_handoff(
    source_dir: &Path,
    target_dir: &Path,
) -> Result<WorktreeHandoffPreflight> {
    let tracked_names_raw =
        run_git(source_dir, &["diff", "--name-only", "HEAD"]).unwrap_or_default();
    let modified_tracked_files: Vec<String> = tracked_names_raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let untracked_raw = run_git_raw(
        source_dir,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )
    .unwrap_or_default();
    let untracked_files: Vec<String> = untracked_raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .filter(|rel| is_safe_relative_asset_path(rel))
        .collect();

    let ignored_raw = run_git_raw(
        source_dir,
        &[
            "ls-files",
            "--others",
            "-i",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
    )
    .unwrap_or_default();
    let ignored_untransferred_files: Vec<String> = ignored_raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).trim_end_matches('/').to_string())
        .filter(|rel| !rel.is_empty() && !rel.starts_with(".codex/worktrees"))
        .take(16)
        .collect();

    let target_dirty_tracked: std::collections::HashSet<String> =
        run_git(target_dir, &["diff", "--name-only", "HEAD"])
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
    let mut conflicting_target_files = Vec::new();
    for rel in &modified_tracked_files {
        if target_dirty_tracked.contains(rel) {
            conflicting_target_files.push(rel.clone());
        }
    }
    for rel in &untracked_files {
        if target_dir.join(rel).exists() && !conflicting_target_files.contains(rel) {
            conflicting_target_files.push(rel.clone());
        }
    }

    let tracked_patch = run_git_raw(source_dir, &["diff", "--binary", "HEAD"]).unwrap_or_default();
    let (clean_apply_possible, check_error) = if tracked_patch.is_empty() {
        (conflicting_target_files.is_empty(), None)
    } else {
        let mut cmd = Command::new("git");
        cnx_protocol::process::hide_std_console_window(&mut cmd);
        cmd.args(["apply", "--check", "--3way", "--whitespace=nowarn", "-"])
            .current_dir(target_dir)
            .env("GIT_TERMINAL_PROMPT", "0");
        match run_cmd_bounded(
            &mut cmd,
            "git apply --check (handoff preflight)",
            Some(&tracked_patch),
            std::time::Duration::from_secs(15),
            32 * 1024,
            64 * 1024,
        ) {
            Ok(out) if out.status.success() => (true, None),
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                (false, (!err.is_empty()).then_some(err))
            }
            Err(err) => (false, Some(err.to_string())),
        }
    };

    Ok(WorktreeHandoffPreflight {
        modified_tracked_files,
        untracked_files,
        ignored_untransferred_files,
        conflicting_target_files,
        clean_apply_possible,
        check_error,
    })
}

/// Captures a restorable `WorktreeArchivedSnapshot` (`.json` + `.patch`) for a single worktree
/// right before pruning or deleting it, preventing silent loss of uncommitted work.
pub fn archive_worktree_before_eviction(
    repo_dir: &Path,
    wt_path: &Path,
    snapshots_dir: &Path,
) -> Result<WorktreeArchivedSnapshot> {
    let root = repo_root(repo_dir)?;
    std::fs::create_dir_all(snapshots_dir)?;
    let base_branch = current_branch(&root).unwrap_or_else(|_| "main".into());
    let head_commit = run_git(wt_path, &["rev-parse", "HEAD"]).unwrap_or_else(|_| "HEAD".into());
    let patch_bytes = run_git_raw(wt_path, &["diff", "--binary", "HEAD"]).unwrap_or_default();
    let untracked_raw = run_git_raw(
        wt_path,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )
    .unwrap_or_default();
    let mut untracked_files = Vec::new();
    for rel_b in untracked_raw.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let rel = String::from_utf8_lossy(rel_b).into_owned();
        if is_safe_relative_asset_path(&rel) {
            let full = wt_path.join(&rel);
            if let Ok(meta) = std::fs::metadata(&full) {
                if meta.is_file() && meta.len() <= 256 * 1024 {
                    if let Ok(bytes) = std::fs::read(&full) {
                        untracked_files.push((rel, bytes));
                    }
                }
            }
        }
    }
    let wt_name = wt_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("wt")
        .to_string();
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let snap_id = format!("{wt_name}-{now_secs}");
    let patch_path = snapshots_dir.join(format!("{snap_id}.patch"));
    std::fs::write(&patch_path, &patch_bytes)?;
    let has_changes = !patch_bytes.is_empty() || !untracked_files.is_empty();
    let snap = WorktreeArchivedSnapshot {
        id: snap_id.clone(),
        worktree_name: wt_name,
        base_branch,
        head_commit,
        created_at: now_secs,
        patch_path,
        untracked_files,
        has_changes,
    };
    let meta_path = snapshots_dir.join(format!("{snap_id}.json"));
    std::fs::write(&meta_path, serde_json::to_vec_pretty(&snap)?)?;
    Ok(snap)
}

/// Convenience wrapper enforcing `MAX_MANAGED_WORKTREES` with automatic snapshot archiving.
pub fn prune_managed_worktrees_with_snapshots(
    repo_dir: &Path,
    protected_paths: &[PathBuf],
    snapshots_dir: &Path,
) -> Result<Vec<WorktreeArchivedSnapshot>> {
    enforce_managed_worktree_quota(
        repo_dir,
        MAX_MANAGED_WORKTREES,
        protected_paths,
        snapshots_dir,
    )
}

pub fn handoff_worktree_changes_to_local(
    repo_dir: &Path,
    worktree_dir: &Path,
    remove_worktree: bool,
    branch_to_delete: Option<&str>,
) -> Result<(usize, usize)> {
    let root = repo_root(repo_dir)?;
    let tracked_patch =
        run_git_raw(worktree_dir, &["diff", "--binary", "HEAD"]).unwrap_or_default();
    let untracked_raw = run_git_raw(
        worktree_dir,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )
    .unwrap_or_default();
    let untracked_paths: Vec<String> = untracked_raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();

    if !tracked_patch.is_empty() {
        let mut cmd = Command::new("git");
        cnx_protocol::process::hide_std_console_window(&mut cmd);
        cmd.args(["apply", "--3way", "--whitespace=nowarn", "-"])
            .current_dir(&root)
            .env("GIT_TERMINAL_PROMPT", "0");
        let out = run_cmd_bounded(
            &mut cmd,
            "git apply (worktree -> local handoff)",
            Some(&tracked_patch),
            std::time::Duration::from_secs(30),
            64 * 1024,
            128 * 1024,
        )
        .context("Failed executing git apply during Worktree -> Local handoff")?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            bail!("Could not cleanly apply Worktree changes onto Local checkout: {err}");
        }
    }

    let mut copied_untracked = 0usize;
    for rel in &untracked_paths {
        if !is_safe_relative_asset_path(rel) {
            continue;
        }
        let src = worktree_dir.join(rel);
        let dst = root.join(rel);
        if src.is_file() {
            if let Some(parent) = dst.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::copy(&src, &dst).is_ok() {
                copied_untracked += 1;
            }
        }
    }

    if remove_worktree {
        let _ = remove_thread_worktree(&root, worktree_dir, branch_to_delete, true);
    }

    Ok((tracked_patch.len(), copied_untracked))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorktreeArchivedSnapshot {
    pub id: String,
    pub worktree_name: String,
    pub base_branch: String,
    pub head_commit: String,
    pub created_at: u64,
    pub patch_path: PathBuf,
    pub untracked_files: Vec<(String, Vec<u8>)>,
    pub has_changes: bool,
}

/// Enforces the managed worktree retention cap (default 15 in managed desktop).
/// Before evicting oldest unprotected worktrees, saves a restorable snapshot (`.json` + `.patch`).
pub fn enforce_managed_worktree_quota(
    repo_dir: &Path,
    max_keep: usize,
    protected_paths: &[PathBuf],
    snapshots_dir: &Path,
) -> Result<Vec<WorktreeArchivedSnapshot>> {
    if max_keep == 0 || !is_git_repo(repo_dir) {
        return Ok(Vec::new());
    }
    let root = repo_root(repo_dir)?;
    let wt_root = default_worktrees_root(&root);
    if !wt_root.is_dir() {
        return Ok(Vec::new());
    }
    let protected_canon: std::collections::HashSet<PathBuf> = protected_paths
        .iter()
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()))
        .collect();

    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(&wt_root)?.flatten() {
        let path = entry.path();
        if !path.is_dir() || !path.join(".git").exists() {
            continue;
        }
        let canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        candidates.push((
            entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH),
            canon,
        ));
    }

    if candidates.len() <= max_keep {
        return Ok(Vec::new());
    }
    // Sort newest first so excess tail items are the oldest managed worktrees.
    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut excess = candidates.len() - max_keep;
    std::fs::create_dir_all(snapshots_dir)?;

    let base_branch = current_branch(&root).unwrap_or_else(|_| "main".into());
    let mut archived = Vec::new();
    for (_, wt_path) in candidates.into_iter().rev() {
        if excess == 0 {
            break;
        }
        if protected_canon.contains(&wt_path) {
            continue;
        }
        let head_commit =
            run_git(&wt_path, &["rev-parse", "HEAD"]).unwrap_or_else(|_| "HEAD".into());
        let patch_bytes = run_git_raw(&wt_path, &["diff", "--binary", "HEAD"]).unwrap_or_default();
        let untracked_raw = run_git_raw(
            &wt_path,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )
        .unwrap_or_default();
        let mut untracked_files = Vec::new();
        for rel_b in untracked_raw.split(|b| *b == 0).filter(|s| !s.is_empty()) {
            let rel = String::from_utf8_lossy(rel_b).into_owned();
            if is_safe_relative_asset_path(&rel) {
                let full = wt_path.join(&rel);
                if let Ok(meta) = std::fs::metadata(&full) {
                    if meta.is_file() && meta.len() <= 256 * 1024 {
                        if let Ok(bytes) = std::fs::read(&full) {
                            untracked_files.push((rel, bytes));
                        }
                    }
                }
            }
        }
        let wt_name = wt_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("wt")
            .to_string();
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let snap_id = format!("{wt_name}-{now_secs}");
        let patch_path = snapshots_dir.join(format!("{snap_id}.patch"));
        std::fs::write(&patch_path, &patch_bytes)?;
        let has_changes = !patch_bytes.is_empty() || !untracked_files.is_empty();
        let snap = WorktreeArchivedSnapshot {
            id: snap_id.clone(),
            worktree_name: wt_name,
            base_branch: base_branch.clone(),
            head_commit,
            created_at: now_secs,
            patch_path,
            untracked_files,
            has_changes,
        };
        let meta_path = snapshots_dir.join(format!("{snap_id}.json"));
        let _ = std::fs::write(&meta_path, serde_json::to_vec_pretty(&snap)?);

        let wt_branch = current_branch(&wt_path).ok().filter(|b| b != "HEAD");
        remove_thread_worktree(&root, &wt_path, wt_branch.as_deref(), true)?;
        archived.push(snap);
        excess -= 1;
    }

    Ok(archived)
}

pub fn list_archived_worktree_snapshots(snapshots_dir: &Path) -> Vec<WorktreeArchivedSnapshot> {
    let Ok(entries) = std::fs::read_dir(snapshots_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("json") {
            if let Ok(bytes) = std::fs::read(&p) {
                if let Ok(snap) = serde_json::from_slice::<WorktreeArchivedSnapshot>(&bytes) {
                    out.push(snap);
                }
            }
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.created_at));
    out
}

/// Restores an archived worktree snapshot back into a live managed detached-HEAD worktree.
pub fn restore_worktree_from_snapshot(
    repo_dir: &Path,
    snapshot: &WorktreeArchivedSnapshot,
) -> Result<WorktreeInfo> {
    let root = repo_root(repo_dir)?;
    let wt_root = default_worktrees_root(&root);
    std::fs::create_dir_all(&wt_root)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let wt_path = wt_root.join(format!("{}-restored-{ts}", snapshot.worktree_name));
    let wt_str = wt_path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Worktree path is not valid UTF-8"))?;
    let target_rev = if run_git(&root, &["rev-parse", "--verify", &snapshot.head_commit]).is_ok() {
        snapshot.head_commit.as_str()
    } else {
        "HEAD"
    };
    run_git(&root, &["worktree", "add", "--detach", wt_str, target_rev])?;
    let canonical = std::fs::canonicalize(&wt_path).unwrap_or(wt_path);
    if let Ok(patch_bytes) = std::fs::read(&snapshot.patch_path) {
        if !patch_bytes.is_empty() {
            let mut cmd = Command::new("git");
            cnx_protocol::process::hide_std_console_window(&mut cmd);
            cmd.args(["apply", "--3way", "--whitespace=nowarn", "-"])
                .current_dir(&canonical)
                .env("GIT_TERMINAL_PROMPT", "0");
            let _ = run_cmd_bounded(
                &mut cmd,
                "git apply (restore archived worktree)",
                Some(&patch_bytes),
                std::time::Duration::from_secs(30),
                64 * 1024,
                128 * 1024,
            );
        }
    }
    for (rel, bytes) in &snapshot.untracked_files {
        if is_safe_relative_asset_path(rel) {
            let dst = canonical.join(rel);
            if let Some(parent) = dst.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(dst, bytes);
        }
    }
    let _ = hydrate_worktree_environment(&root, &canonical);
    Ok(WorktreeInfo {
        path: canonical,
        branch: String::new(),
        base_branch: snapshot.base_branch.clone(),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeBootstrapSuggestion {
    pub missing_env_files: Vec<String>,
    pub missing_dependency_dirs: Vec<String>,
}

impl WorktreeBootstrapSuggestion {
    pub fn is_empty(&self) -> bool {
        self.missing_env_files.is_empty() && self.missing_dependency_dirs.is_empty()
    }
}

const ZERO_CONFIG_ENV_CANDIDATES: &[&str] =
    &[".env", ".env.local", ".env.development", ".env.test"];

const ZERO_CONFIG_DEP_DIR_CANDIDATES: &[&str] = &[
    "node_modules",
    ".venv",
    "venv",
    "target",
    "vendor",
    ".pnpm-store",
];

pub fn detect_worktree_bootstrap_suggestions(
    repo_dir: &Path,
    worktree_dir: &Path,
) -> WorktreeBootstrapSuggestion {
    let mut out = WorktreeBootstrapSuggestion::default();
    let Ok(canon_repo) = std::fs::canonicalize(repo_dir) else {
        return out;
    };
    let Ok(canon_wt) = std::fs::canonicalize(worktree_dir) else {
        return out;
    };
    if canon_repo == canon_wt {
        return out;
    }
    for env_rel in ZERO_CONFIG_ENV_CANDIDATES {
        let src = canon_repo.join(env_rel);
        let dst = canon_wt.join(env_rel);
        if let Ok(meta) = std::fs::symlink_metadata(&src) {
            if meta.is_file()
                && !meta.file_type().is_symlink()
                && std::fs::symlink_metadata(&dst).is_err()
            {
                out.missing_env_files.push((*env_rel).to_string());
            }
        }
    }
    for dep_rel in ZERO_CONFIG_DEP_DIR_CANDIDATES {
        let src = canon_repo.join(dep_rel);
        let dst = canon_wt.join(dep_rel);
        if let Ok(meta) = std::fs::symlink_metadata(&src) {
            if meta.is_dir() && std::fs::symlink_metadata(&dst).is_err() {
                out.missing_dependency_dirs.push((*dep_rel).to_string());
            }
        }
    }
    out
}

pub fn apply_worktree_zero_config_bootstrap(
    repo_dir: &Path,
    worktree_dir: &Path,
    persist_config: bool,
) -> Result<WorktreeHydrateReport> {
    let canon_repo = std::fs::canonicalize(repo_dir)
        .with_context(|| format!("Failed to canonicalize repo {}", repo_dir.display()))?;
    let canon_wt = std::fs::canonicalize(worktree_dir)
        .with_context(|| format!("Failed to canonicalize worktree {}", worktree_dir.display()))?;
    let suggestion = detect_worktree_bootstrap_suggestions(&canon_repo, &canon_wt);
    let mut report = WorktreeHydrateReport::default();

    for env_rel in &suggestion.missing_env_files {
        if !is_safe_relative_asset_path(env_rel) {
            continue;
        }
        let src = canon_repo.join(env_rel);
        let dst = canon_wt.join(env_rel);
        if std::fs::symlink_metadata(&dst).is_err() && std::fs::copy(&src, &dst).is_ok() {
            report.copied.push(env_rel.clone());
        }
    }

    for dep_rel in &suggestion.missing_dependency_dirs {
        if !is_safe_relative_asset_path(dep_rel) {
            continue;
        }
        let src = canon_repo.join(dep_rel);
        let dst = canon_wt.join(dep_rel);
        if std::fs::symlink_metadata(&dst).is_ok() {
            continue;
        }
        #[cfg(unix)]
        let ok = std::os::unix::fs::symlink(&src, &dst).is_ok();
        #[cfg(windows)]
        let ok = std::os::windows::fs::symlink_dir(&src, &dst).is_ok();
        #[cfg(not(any(unix, windows)))]
        let ok = false;
        if ok {
            report.symlinked.push(dep_rel.clone());
        }
    }

    if persist_config && (!report.copied.is_empty() || !report.symlinked.is_empty()) {
        let cfg_path = canon_repo.join(".codex").join("worktree.json");
        let mut cfg: WorktreeHydrateConfig = std::fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        for item in &report.copied {
            if !cfg.copy_files.contains(item) {
                cfg.copy_files.push(item.clone());
            }
        }
        for item in &report.symlinked {
            if !cfg.symlink_paths.contains(item) {
                cfg.symlink_paths.push(item.clone());
            }
        }
        let raw = serde_json::to_string_pretty(&cfg)?;
        let _ = save_worktree_hydrate_json(&canon_repo, &raw);
    }

    Ok(report)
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
        run_git(root, &["config", "core.autocrlf", "false"]).unwrap();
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
        assert_eq!(
            fs::read_to_string(repo.path().join("README.md")).unwrap(),
            "hello\n"
        );
        assert!(!repo.path().join("added.txt").exists());

        let applied = apply_worktree_to_base(&info.path, repo.path(), &info.base_branch).unwrap();
        assert_eq!(applied.applied_files, 2);
        assert!(applied.patch_bytes > 0);
        assert!(!applied.committed_in_worktree);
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
        assert!(!list_branches(repo.path()).unwrap().contains(&info.branch));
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
        assert!(entries
            .iter()
            .any(|e| e.branch == info.branch && !e.is_main));

        // Worktree starts at base HEAD, so it is clean & merged -> prune removes it.
        let pruned = prune_merged_worktrees(repo.path()).unwrap();
        assert!(pruned
            .iter()
            .any(|p| p == &info.path || p.ends_with(info.path.file_name().unwrap())));
    }

    #[test]
    fn handoff_local_changes_moves_tracked_and_untracked_to_worktree() {
        let repo = init_temp_repo();
        fs::write(repo.path().join("README.md"), "modified locally\n").unwrap();
        fs::write(repo.path().join("scratch.txt"), "untracked note\n").unwrap();

        let res = handoff_local_changes_to_worktree(repo.path(), "handoff-demo", true).unwrap();
        assert!(res.transferred_tracked_bytes > 0);
        assert_eq!(res.transferred_untracked_files, 1);
        assert!(res.local_cleaned);
        assert!(res.backup_stash_ref.is_some());

        // Worktree contains both changes; main checkout is clean again.
        assert_eq!(
            fs::read_to_string(res.worktree.path.join("README.md")).unwrap(),
            "modified locally\n"
        );
        assert_eq!(
            fs::read_to_string(res.worktree.path.join("scratch.txt")).unwrap(),
            "untracked note\n"
        );
        assert!(!repo.path().join("scratch.txt").exists());
        assert_eq!(
            fs::read_to_string(repo.path().join("README.md")).unwrap(),
            "hello\n"
        );

        let _ = remove_thread_worktree(
            repo.path(),
            &res.worktree.path,
            Some(&res.worktree.branch),
            true,
        );
    }

    #[test]
    fn hydrates_env_and_worktree_json_assets_safely_without_traversal() {
        let repo = init_temp_repo();
        fs::write(repo.path().join(".env"), "PORT=4000\n").unwrap();
        fs::create_dir_all(repo.path().join(".codex")).unwrap();
        fs::create_dir_all(repo.path().join("config")).unwrap();
        fs::write(repo.path().join("config/local.json"), "{\"ok\":true}").unwrap();
        fs::write(
            repo.path().join(".codex/worktree.json"),
            r#"{"copy_files":["config/local.json","../outside.txt"],"symlink_paths":[]}"#,
        )
        .unwrap();

        let wt_root = tempdir().unwrap();
        let info = create_thread_worktree_in(repo.path(), "hydrate-test", wt_root.path()).unwrap();
        assert_eq!(
            fs::read_to_string(info.path.join(".env")).unwrap(),
            "PORT=4000\n"
        );
        assert_eq!(
            fs::read_to_string(info.path.join("config/local.json")).unwrap(),
            "{\"ok\":true}"
        );

        assert!(save_worktree_hydrate_json(repo.path(), "{not json").is_err());
        assert!(save_worktree_hydrate_json(
            repo.path(),
            r#"{"copy_files":["../secret"],"symlink_paths":[]}"#
        )
        .is_err());
        let saved = save_worktree_hydrate_json(
            repo.path(),
            r#"{"copy_files":[".env.local"],"symlink_paths":[]}"#,
        )
        .unwrap();
        assert!(saved.ends_with(".codex/worktree.json"));
        let (_, loaded) = read_worktree_hydrate_json(repo.path());
        assert!(loaded.contains(".env.local"));
    }

    #[test]
    fn rejects_flag_branch_names_and_refuses_removing_non_worktree_directory() {
        let repo = init_temp_repo();
        assert!(checkout_branch(repo.path(), "-f").is_err());
        assert!(checkout_branch(repo.path(), "--detach").is_err());
        assert!(remove_thread_worktree(repo.path(), repo.path(), None, false).is_err());

        let unrelated = tempdir().unwrap();
        fs::write(unrelated.path().join("keep.txt"), "safe").unwrap();
        assert!(remove_thread_worktree(repo.path(), unrelated.path(), None, false).is_err());
        assert!(unrelated.path().join("keep.txt").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn hydrate_skips_symlinked_env_escaping_repo() {
        let repo = init_temp_repo();
        let outside = tempdir().unwrap();
        let secret = outside.path().join("secret.env");
        fs::write(&secret, "TOP_SECRET=1\n").unwrap();
        std::os::unix::fs::symlink(&secret, repo.path().join(".env")).unwrap();

        let wt_root = tempdir().unwrap();
        let info = create_thread_worktree_in(repo.path(), "symlink-test", wt_root.path()).unwrap();
        assert!(!info.path.join(".env").exists());
    }

    #[test]
    fn hydrate_copies_worktreeinclude_exact_dir_and_glob_entries() {
        let repo = init_temp_repo();
        fs::create_dir_all(repo.path().join("config/certs")).unwrap();
        fs::write(repo.path().join("config/certs/dev.pem"), "CERT").unwrap();
        fs::write(repo.path().join("app.local.json"), "{\"dev\":true}").unwrap();
        fs::write(repo.path().join("secret.key"), "KEY").unwrap();
        fs::write(
            repo.path().join(".worktreeinclude"),
            "# Official Codex worktreeinclude\nconfig/certs/\n*.local.json\n./secret.key\n../escape.txt\n",
        )
        .unwrap();

        let wt_root = tempdir().unwrap();
        let info =
            create_thread_worktree_in(repo.path(), "wt-include-test", wt_root.path()).unwrap();
        assert_eq!(
            fs::read_to_string(info.path.join("config/certs/dev.pem")).unwrap(),
            "CERT"
        );
        assert_eq!(
            fs::read_to_string(info.path.join("app.local.json")).unwrap(),
            "{\"dev\":true}"
        );
        assert_eq!(
            fs::read_to_string(info.path.join("secret.key")).unwrap(),
            "KEY"
        );
    }

    #[test]
    fn detached_worktree_branch_creation_reverse_handoff_and_environment_toml_work() {
        let repo = init_temp_repo();
        fs::create_dir_all(repo.path().join(".codex")).unwrap();
        fs::write(
            repo.path().join(".codex/environment.toml"),
            "setup = \"echo ok > .setup_ran\"\n\n[[actions]]\nlabel = \"Run\"\ncommand = \"cargo run\"\nicon = \"run\"\n[[actions]]\nlabel = \"Test\"\ncommand = \"cargo test\"\nicon = \"test\"\n",
        )
        .unwrap();
        let acts = load_or_detect_local_environment_actions(repo.path());
        assert_eq!(acts.len(), 2);
        assert_eq!(acts[0].label, "Run");
        assert_eq!(acts[1].icon, "test");

        let wt_root = tempdir().unwrap();
        let info =
            create_detached_thread_worktree_in(repo.path(), "detached-1", wt_root.path()).unwrap();
        assert!(
            info.branch.is_empty(),
            "detached worktree must not create a branch"
        );
        let _ = run_worktree_setup_script(repo.path(), &info.path).unwrap();
        assert!(info.path.join(".setup_ran").exists());

        let created_br = create_branch_in_worktree(&info.path, "codex/promoted-1").unwrap();
        assert_eq!(created_br, "codex/promoted-1");
        assert_eq!(current_branch(&info.path).unwrap(), "codex/promoted-1");

        fs::write(info.path.join("README.md"), "from-detached-wt\n").unwrap();
        fs::write(info.path.join("new_from_wt.txt"), "fresh\n").unwrap();
        let (bytes, untracked) = handoff_worktree_changes_to_local(
            repo.path(),
            &info.path,
            true,
            Some("codex/promoted-1"),
        )
        .unwrap();
        assert!(bytes > 0);
        assert!(untracked >= 1);
        assert_eq!(
            fs::read_to_string(repo.path().join("README.md")).unwrap(),
            "from-detached-wt\n"
        );
        assert_eq!(
            fs::read_to_string(repo.path().join("new_from_wt.txt")).unwrap(),
            "fresh\n"
        );
        assert!(!info.path.exists());
    }

    #[test]
    fn hydrate_copies_local_agents_override_and_resolves_per_os_environment_setup() {
        let repo = init_temp_repo();
        fs::write(
            repo.path().join("AGENTS.override.md"),
            "# Local developer overrides\n- Prefer minimal diffs\n",
        )
        .unwrap();

        let wt_root = tempdir().unwrap();
        let info =
            create_thread_worktree_in(repo.path(), "wt-agents-override", wt_root.path()).unwrap();
        assert_eq!(
            fs::read_to_string(info.path.join("AGENTS.override.md")).unwrap(),
            "# Local developer overrides\n- Prefer minimal diffs\n"
        );

        let env_toml = r#"
setup = "npm ci"
setup_macos = "pnpm install --frozen-lockfile"
setup_windows = "pnpm.cmd install --frozen-lockfile"
"#;
        assert_eq!(
            resolve_environment_setup_for_os(env_toml, "macos").as_deref(),
            Some("pnpm install --frozen-lockfile")
        );
        assert_eq!(
            resolve_environment_setup_for_os(env_toml, "windows").as_deref(),
            Some("pnpm.cmd install --frozen-lockfile")
        );
        assert_eq!(
            resolve_environment_setup_for_os(env_toml, "linux").as_deref(),
            Some("npm ci")
        );
    }

    #[test]
    fn zero_config_worktree_doctor_detects_and_symlinks_dependency_caches() {
        let repo = init_temp_repo();
        let wt_root = tempdir().unwrap();
        let info =
            create_detached_thread_worktree_in(repo.path(), "wt-doc", wt_root.path()).unwrap();

        fs::write(repo.path().join(".env.local"), "API_PORT=9090\n").unwrap();
        fs::create_dir_all(repo.path().join("node_modules/pkg")).unwrap();
        fs::write(
            repo.path().join("node_modules/pkg/index.js"),
            "module.exports = 1;",
        )
        .unwrap();

        let suggestion = detect_worktree_bootstrap_suggestions(repo.path(), &info.path);
        assert_eq!(suggestion.missing_env_files, vec![".env.local".to_string()]);
        assert_eq!(
            suggestion.missing_dependency_dirs,
            vec!["node_modules".to_string()]
        );

        let applied = apply_worktree_zero_config_bootstrap(repo.path(), &info.path, true).unwrap();
        assert_eq!(applied.copied, vec![".env.local".to_string()]);
        assert_eq!(applied.symlinked, vec!["node_modules".to_string()]);
        assert!(info.path.join("node_modules/pkg/index.js").is_file());
        assert!(detect_worktree_bootstrap_suggestions(repo.path(), &info.path).is_empty());
        let (_, saved_cfg) = read_worktree_hydrate_json(repo.path());
        assert!(saved_cfg.contains("node_modules"));
    }

    #[test]
    fn handoff_preflight_local_env_config_and_single_snapshot_archive_work() {
        let repo = init_temp_repo();
        fs::write(repo.path().join(".gitignore"), "*.log\n").unwrap();

        let cfg = LocalEnvironmentConfig {
            setup: "cargo fetch".into(),
            setup_macos: "cargo fetch --locked".into(),
            actions: vec![LocalEnvironmentAction {
                id: "act-check".into(),
                label: "Verify".into(),
                command: "cargo test --workspace".into(),
                icon: "test".into(),
            }],
            ..Default::default()
        };
        let saved_toml = save_local_environment_config(repo.path(), &cfg).unwrap();
        assert!(saved_toml.is_file());
        let loaded_cfg = load_local_environment_config(repo.path());
        assert_eq!(loaded_cfg.setup, "cargo fetch");
        assert_eq!(loaded_cfg.setup_macos, "cargo fetch --locked");
        assert_eq!(loaded_cfg.actions.len(), 1);
        assert_eq!(loaded_cfg.actions[0].label, "Verify");

        let wt_root = tempdir().unwrap();
        let info = create_detached_thread_worktree_in(repo.path(), "wt-preflight", wt_root.path())
            .unwrap();
        fs::write(info.path.join(".gitignore"), "*.log\n").unwrap();
        fs::write(info.path.join("README.md"), "updated in worktree\n").unwrap();
        fs::write(info.path.join("added.txt"), "untracked payload\n").unwrap();
        fs::write(info.path.join("debug.log"), "ignored log\n").unwrap();

        let preflight = preview_worktree_handoff(&info.path, repo.path()).unwrap();
        assert!(preflight
            .modified_tracked_files
            .contains(&"README.md".to_string()));
        assert!(preflight.untracked_files.contains(&"added.txt".to_string()));
        assert!(!preflight.untracked_files.contains(&"debug.log".to_string()));
        assert!(preflight
            .ignored_untransferred_files
            .contains(&"debug.log".to_string()));
        assert!(preflight.clean_apply_possible);

        let snaps_dir = tempdir().unwrap();
        let snap =
            archive_worktree_before_eviction(repo.path(), &info.path, snaps_dir.path()).unwrap();
        assert!(snap.has_changes);
        remove_thread_worktree(repo.path(), &info.path, None, true).unwrap();
        assert!(!info.path.exists());

        let restored = restore_worktree_from_snapshot(repo.path(), &snap).unwrap();
        assert_eq!(
            fs::read_to_string(restored.path.join("README.md")).unwrap(),
            "updated in worktree\n"
        );
        assert_eq!(
            fs::read_to_string(restored.path.join("added.txt")).unwrap(),
            "untracked payload\n"
        );
    }
}
