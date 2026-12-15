use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use cnx_protocol::tool::{Tool, ToolRegistry};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

/// Local-only workspace tools that must be removed when a session is routed to a remote SSH host
/// or remote sandbox container so the model cannot accidentally mutate or query the local machine.
pub const LOCAL_ONLY_HOST_TOOLS: &[&str] = &[
    "exec_command",
    "write_stdin",
    "stop_process",
    "semantic_search",
    "office",
    "lsp_definition",
    "lsp_references",
    "lsp_hover",
    "lsp_diagnostics",
    "lsp_rename",
];

const REMOTE_BASH_INLINE_LIMIT_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectRemoteMode {
    #[default]
    Ssh,
    DockerExec,
}

impl DirectRemoteMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ssh => "SSH",
            Self::DockerExec => "Docker Exec",
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectRemoteConfig {
    pub enabled: bool,
    pub mode: DirectRemoteMode,
    /// SSH host (e.g. `dev@10.0.0.5` or `~/.ssh/config` alias) or running Docker container name/ID.
    pub target: String,
    pub remote_workdir: String,
    pub ssh_port: u16,
    pub identity_file: String,
    /// Enables OpenSSH `ControlMaster=auto` connection multiplexing (`ControlPersist=600`).
    #[serde(default = "default_true")]
    pub ssh_multiplex: bool,
}

impl Default for DirectRemoteConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: DirectRemoteMode::Ssh,
            target: String::new(),
            remote_workdir: "/workspace".into(),
            ssh_port: 22,
            identity_file: String::new(),
            ssh_multiplex: true,
        }
    }
}

/// Concrete non-wildcard host alias discovered from `~/.ssh/config`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshHostEntry {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
}

impl SshHostEntry {
    pub fn target_spec(&self) -> String {
        self.alias.clone()
    }
}

/// Discovers concrete SSH host aliases from `<home>/.ssh/config`.
pub fn discover_ssh_config_hosts(home_dir: Option<&Path>) -> Vec<SshHostEntry> {
    let Some(home) = home_dir else {
        return Vec::new();
    };
    let cfg_path = home.join(".ssh").join("config");
    let Ok(raw) = std::fs::read_to_string(&cfg_path) else {
        return Vec::new();
    };
    parse_ssh_config_str(&raw)
}

pub fn discover_default_ssh_config_hosts() -> Vec<SshHostEntry> {
    discover_ssh_config_hosts(cnx_protocol::paths::user_home_dir().as_deref())
}

pub fn parse_ssh_config_str(raw: &str) -> Vec<SshHostEntry> {
    let mut out: Vec<SshHostEntry> = Vec::new();
    let mut active_indices: Vec<usize> = Vec::new();

    for raw_line in raw.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(2, |c: char| c.is_whitespace() || c == '=');
        let Some(key_raw) = parts.next() else {
            continue;
        };
        let val = parts.next().unwrap_or("").trim().trim_matches('"');
        if val.is_empty() {
            continue;
        }
        let key = key_raw.to_ascii_lowercase();
        match key.as_str() {
            "host" => {
                active_indices.clear();
                for pat in val.split_whitespace() {
                    let clean = pat.trim_matches('"');
                    if clean.is_empty()
                        || clean.contains('*')
                        || clean.contains('?')
                        || clean.starts_with('!')
                        || clean.starts_with('-')
                    {
                        continue;
                    }
                    if let Some(pos) = out.iter().position(|e| e.alias == clean) {
                        active_indices.push(pos);
                    } else {
                        out.push(SshHostEntry {
                            alias: clean.to_string(),
                            ..Default::default()
                        });
                        active_indices.push(out.len() - 1);
                    }
                }
            }
            "match" => {
                active_indices.clear();
            }
            "hostname" => {
                for &idx in &active_indices {
                    if out[idx].hostname.is_none() {
                        out[idx].hostname = Some(val.to_string());
                    }
                }
            }
            "user" => {
                for &idx in &active_indices {
                    if out[idx].user.is_none() {
                        out[idx].user = Some(val.to_string());
                    }
                }
            }
            "port" => {
                if let Ok(port) = val.parse::<u16>() {
                    for &idx in &active_indices {
                        if out[idx].port.is_none() {
                            out[idx].port = Some(port);
                        }
                    }
                }
            }
            "identityfile" => {
                for &idx in &active_indices {
                    if out[idx].identity_file.is_none() {
                        out[idx].identity_file = Some(val.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

pub fn shell_single_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

pub(crate) fn validate_safe_cli_value(val: &str, field: &str, allow_spaces: bool) -> Result<()> {
    anyhow::ensure!(!val.starts_with('-'), "{field} must not start with '-'");
    anyhow::ensure!(
        !val.contains('\0') && !val.contains('\r') && !val.contains('\n'),
        "{field} contains invalid control characters"
    );
    if !allow_spaces {
        anyhow::ensure!(
            !val.chars().any(char::is_whitespace),
            "{field} must not contain whitespace"
        );
    }
    Ok(())
}

/// Validates and normalizes a tool path so it stays strictly inside `remote_workdir`.
/// Returns a clean POSIX relative path under `remote_workdir` (or `"."` for the workspace root).
pub fn normalize_remote_workspace_path(
    remote_workdir: &str,
    requested_path: &str,
) -> Result<String> {
    let req = requested_path.trim();
    anyhow::ensure!(!req.is_empty(), "Remote file path must not be empty");
    anyhow::ensure!(
        !req.contains('\0') && !req.contains('\r') && !req.contains('\n'),
        "Remote file path contains invalid control characters"
    );

    let norm_posix = |p: &str| -> Result<(bool, Vec<String>)> {
        let replaced = p.replace('\\', "/");
        let is_abs = replaced.starts_with('/');
        let mut stack: Vec<String> = Vec::new();
        for seg in replaced.split('/') {
            if seg.is_empty() || seg == "." {
                continue;
            }
            if seg == ".." {
                if stack.pop().is_none() && !is_abs {
                    bail!("Path '{requested_path}' escapes remote_workdir");
                }
            } else {
                stack.push(seg.to_string());
            }
        }
        Ok((is_abs, stack))
    };

    let workdir_trimmed = remote_workdir.trim();
    if req.starts_with('/') || req.starts_with('\\') {
        if workdir_trimmed.is_empty() || workdir_trimmed == "." {
            bail!(
                "Absolute path '{requested_path}' is not permitted when remote_workdir is relative"
            );
        }
        let (wd_abs, wd_segs) = norm_posix(workdir_trimmed)?;
        let (_, req_segs) = norm_posix(req)?;
        if !wd_abs || req_segs.len() < wd_segs.len() || req_segs[..wd_segs.len()] != wd_segs[..] {
            bail!("Absolute path '{requested_path}' escapes remote_workdir '{workdir_trimmed}'");
        }
        let rel = &req_segs[wd_segs.len()..];
        if rel.is_empty() {
            Ok(".".into())
        } else {
            Ok(rel.join("/"))
        }
    } else {
        let (_, rel_segs) = norm_posix(req)?;
        if rel_segs.is_empty() {
            Ok(".".into())
        } else {
            Ok(rel_segs.join("/"))
        }
    }
}

fn ensure_ssh_control_socket_dir() -> Option<PathBuf> {
    #[cfg(not(unix))]
    {
        None
    }
    #[cfg(unix)]
    {
        // Keep socket path short (< 104 bytes SUN_LEN limit on macOS/BSD).
        let dir = cnx_protocol::paths::user_home_dir()
            .map(|h| h.join(".codex-native").join("ssh"))
            .filter(|p| p.to_string_lossy().len() < 76)
            .unwrap_or_else(|| {
                let uid = unsafe { libc::geteuid() };
                PathBuf::from(format!("/tmp/cnx-ssh-{uid}"))
            });
        if std::fs::create_dir_all(&dir).is_ok() {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            Some(dir)
        } else {
            None
        }
    }
}

pub(crate) struct BoundedProcessOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

async fn drain_bounded_stream(
    mut stream: impl AsyncRead + Unpin,
    max_bytes: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut out = Vec::with_capacity(max_bytes.min(8192));
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            break;
        }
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
    Ok((out, truncated))
}

pub(crate) async fn run_tokio_cmd_bounded(
    bin: &str,
    args: &[String],
    cwd: Option<&Path>,
    stdin_bytes: Option<&[u8]>,
    timeout: Duration,
    max_stdout: usize,
    max_stderr: usize,
) -> Result<BoundedProcessOutput> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .kill_on_drop(true);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to execute {bin}"))?;

    let child_stdin = child.stdin.take();
    let child_stdout = child.stdout.take().context("Process stdout unavailable")?;
    let child_stderr = child.stderr.take().context("Process stderr unavailable")?;

    let io_and_wait = async {
        let write_fut = async {
            if let (Some(mut stdin), Some(bytes)) = (child_stdin, stdin_bytes) {
                let _ = stdin.write_all(bytes).await;
                let _ = stdin.shutdown().await;
            }
        };
        let ((), stdout_res, stderr_res) = tokio::join!(
            write_fut,
            drain_bounded_stream(child_stdout, max_stdout),
            drain_bounded_stream(child_stderr, max_stderr),
        );
        let status = child
            .wait()
            .await
            .with_context(|| format!("Failed waiting for {bin}"))?;
        let (stdout, stdout_truncated) = stdout_res?;
        let (stderr, stderr_truncated) = stderr_res?;
        Ok::<_, anyhow::Error>(BoundedProcessOutput {
            status,
            stdout,
            stderr,
            stdout_truncated,
            stderr_truncated,
        })
    };

    tokio::time::timeout(timeout, io_and_wait)
        .await
        .with_context(|| {
            format!(
                "{bin} command timed out after {:.0}s",
                timeout.as_secs_f32()
            )
        })?
}

fn build_ssh_base_args(cfg: &DirectRemoteConfig) -> Result<Vec<String>> {
    let mut args = vec![
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=10".to_string(),
        "-o".to_string(),
        "ServerAliveInterval=30".to_string(),
        "-o".to_string(),
        "ServerAliveCountMax=3".to_string(),
    ];
    if cfg.ssh_multiplex {
        if let Some(sock_dir) = ensure_ssh_control_socket_dir() {
            let sock_tpl = sock_dir.join("cm-%C");
            args.push("-o".to_string());
            args.push("ControlMaster=auto".to_string());
            args.push("-o".to_string());
            args.push(format!("ControlPath={}", sock_tpl.display()));
            args.push("-o".to_string());
            args.push("ControlPersist=600".to_string());
        }
    }
    if cfg.ssh_port != 0 && cfg.ssh_port != 22 {
        args.push("-p".to_string());
        args.push(cfg.ssh_port.to_string());
    }
    if !cfg.identity_file.trim().is_empty() {
        let ident = cfg.identity_file.trim();
        validate_safe_cli_value(ident, "SSH identity_file", true)?;
        args.push("-i".to_string());
        args.push(ident.to_string());
    }
    Ok(args)
}

pub fn build_remote_shell_command(
    cfg: &DirectRemoteConfig,
    remote_cmd: &str,
) -> Result<(String, Vec<String>)> {
    let target = cfg.target.trim();
    anyhow::ensure!(
        !target.is_empty(),
        "Direct remote target (host or container) must not be empty"
    );
    validate_safe_cli_value(target, "Direct remote target", false)?;

    let workdir = if cfg.remote_workdir.trim().is_empty() {
        "."
    } else {
        cfg.remote_workdir.trim()
    };

    match cfg.mode {
        DirectRemoteMode::Ssh => {
            let mut args = build_ssh_base_args(cfg)?;
            args.push("--".to_string());
            args.push(target.to_string());
            let wrapped = if workdir == "." {
                remote_cmd.to_string()
            } else {
                format!("cd {} && {}", shell_single_quote(workdir), remote_cmd)
            };
            args.push(wrapped);
            Ok(("ssh".into(), args))
        }
        DirectRemoteMode::DockerExec => {
            let mut args = vec!["exec".to_string()];
            if workdir != "." {
                validate_safe_cli_value(workdir, "Docker remote_workdir", true)?;
                args.push("-w".to_string());
                args.push(workdir.to_string());
            }
            args.push(target.to_string());
            args.push("sh".to_string());
            args.push("-lc".to_string());
            args.push(remote_cmd.to_string());
            Ok((resolve_container_cli().into(), args))
        }
    }
}

/// Gracefully closes an active OpenSSH `ControlMaster` socket for `cfg` if one is running.
pub async fn close_ssh_control_master(cfg: &DirectRemoteConfig) {
    if cfg.mode != DirectRemoteMode::Ssh || !cfg.ssh_multiplex {
        return;
    }
    let target = cfg.target.trim();
    if target.is_empty() || validate_safe_cli_value(target, "target", false).is_err() {
        return;
    }
    let Ok(mut args) = build_ssh_base_args(cfg) else {
        return;
    };
    args.push("-O".into());
    args.push("exit".into());
    args.push("--".into());
    args.push(target.to_string());
    let _ =
        run_tokio_cmd_bounded("ssh", &args, None, None, Duration::from_secs(5), 4096, 4096).await;
}

fn resolve_container_cli() -> &'static str {
    let path_var = std::env::var_os("PATH");
    if let Some(paths) = path_var.as_deref() {
        for bin in ["docker", "podman"] {
            if std::env::split_paths(paths).any(|dir| {
                let candidate = dir.join(bin);
                candidate.is_file() || cfg!(windows) && dir.join(format!("{bin}.exe")).is_file()
            }) {
                return bin;
            }
        }
    }
    "docker"
}

async fn run_direct_remote_raw_stdout(
    cfg: &DirectRemoteConfig,
    remote_cmd: &str,
    stdin_bytes: Option<&[u8]>,
    timeout_secs: u64,
    max_stdout: usize,
) -> Result<Vec<u8>> {
    let (bin, args) = build_remote_shell_command(cfg, remote_cmd)?;
    let out = run_tokio_cmd_bounded(
        &bin,
        &args,
        None,
        stdin_bytes,
        Duration::from_secs(timeout_secs.clamp(5, 600)),
        max_stdout,
        256 * 1024,
    )
    .await?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        bail!(
            "{} exited with {}: {}{}",
            bin,
            out.status.code().unwrap_or(-1),
            stdout.trim(),
            if stderr.trim().is_empty() {
                String::new()
            } else {
                format!(" {}", stderr.trim())
            }
        );
    }
    if out.stdout_truncated {
        bail!("Remote file exceeds {} bytes tool read cap", max_stdout);
    }
    Ok(out.stdout)
}

/// Sanitize a remote relative path into a safe single file name inside a local destination folder,
/// picking a non-colliding `stem (N).ext` path if the file already exists.
pub fn resolve_unique_download_dest(dest_dir: &Path, remote_rel_path: &str) -> PathBuf {
    let raw_name = Path::new(remote_rel_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("download.bin");
    let clean_name: String = raw_name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c == '\0' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let base_name = if clean_name.trim_matches('.').is_empty() {
        "download.bin".to_string()
    } else {
        clean_name
    };
    let initial = dest_dir.join(&base_name);
    if !initial.exists() {
        return initial;
    }
    let p = Path::new(&base_name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("download");
    let ext = p.extension().and_then(|s| s.to_str());
    for idx in 1..1000 {
        let candidate_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({idx}).{e}"),
            _ => format!("{stem} ({idx})"),
        };
        let candidate = dest_dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    dest_dir.join(format!("{stem}-copy"))
}

/// Downloads a file from an SSH or DockerExec project workspace directly into `dest_dir`
/// (typically `~/Downloads`), returning the written local path.
pub async fn download_direct_remote_file(
    cfg: &DirectRemoteConfig,
    rel_path: &str,
    dest_dir: &Path,
) -> Result<PathBuf> {
    let norm = normalize_remote_workspace_path(&cfg.remote_workdir, rel_path)?;
    let cmd = format!("cat -- {}", shell_single_quote(&norm));
    let bytes = run_direct_remote_raw_stdout(cfg, &cmd, None, 120, 64 * 1024 * 1024).await?;
    tokio::fs::create_dir_all(dest_dir)
        .await
        .with_context(|| format!("Failed creating download folder {}", dest_dir.display()))?;
    let target = resolve_unique_download_dest(dest_dir, &norm);
    tokio::fs::write(&target, &bytes)
        .await
        .with_context(|| format!("Failed writing downloaded copy to {}", target.display()))?;
    Ok(target)
}

async fn run_direct_remote_shell_with_input(
    cfg: &DirectRemoteConfig,
    remote_cmd: &str,
    stdin_bytes: Option<&[u8]>,
    timeout_secs: u64,
    max_stdout: usize,
) -> Result<String> {
    let (bin, args) = build_remote_shell_command(cfg, remote_cmd)?;
    let out = run_tokio_cmd_bounded(
        &bin,
        &args,
        None,
        stdin_bytes,
        Duration::from_secs(timeout_secs.clamp(5, 600)),
        max_stdout,
        256 * 1024,
    )
    .await?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut combined = format!("{stdout}{stderr}");
    if out.stdout_truncated || out.stderr_truncated {
        combined.push_str("\n[output truncated]");
    }
    if !out.status.success() {
        bail!(
            "{} exited with {}: {}",
            bin,
            out.status.code().unwrap_or(-1),
            combined.trim()
        );
    }
    Ok(combined)
}

pub async fn run_direct_remote_shell(
    cfg: &DirectRemoteConfig,
    remote_cmd: &str,
    timeout_secs: u64,
) -> Result<String> {
    run_direct_remote_shell_with_input(cfg, remote_cmd, None, timeout_secs, 4 * 1024 * 1024).await
}

pub async fn test_direct_remote_connection(cfg: &DirectRemoteConfig) -> Result<String> {
    let out = run_direct_remote_shell(cfg, "pwd && uname -a", 15).await?;
    Ok(out.trim().to_string())
}

fn spool_remote_bash_output(full: &str) -> String {
    if full.len() <= REMOTE_BASH_INLINE_LIMIT_BYTES {
        return full.to_string();
    }
    let head: String = full.chars().take(24_000).collect();
    let tail_chars: Vec<char> = full.chars().rev().take(16_000).collect();
    let tail: String = tail_chars.into_iter().rev().collect();
    let spool_note = cnx_protocol::paths::user_home_dir()
        .map(|h| h.join(".codex-native").join("spool"))
        .and_then(|dir| {
            std::fs::create_dir_all(&dir).ok()?;
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let path = dir.join(format!("remote-bash-{ts}.log"));
            std::fs::write(&path, full.as_bytes()).ok()?;
            Some(format!(
                "\n\n[Full remote output ({} bytes) spooled locally to {}]",
                full.len(),
                path.display()
            ))
        })
        .unwrap_or_else(|| {
            format!(
                "\n\n[Remote output elided middle ({} total bytes)]",
                full.len()
            )
        });
    format!("{head}\n\n... [middle elided] ...\n\n{tail}{spool_note}")
}

/// Pure-Rust string replacement matching `EditFileTool` semantics (with optional `replace_all`).
pub fn apply_exact_edit_to_text(
    display_path: &str,
    content: &str,
    target: &str,
    replacement: &str,
    replace_all: bool,
) -> Result<(String, usize)> {
    anyhow::ensure!(!target.is_empty(), "target_content must not be empty");
    let indices: Vec<usize> = content.match_indices(target).map(|(i, _)| i).collect();
    if indices.is_empty() {
        bail!("target_content not found in '{display_path}'");
    }
    if indices.len() > 1 && !replace_all {
        bail!(
            "target_content found {} times in '{}'; provide more surrounding context or set replace_all=true",
            indices.len(),
            display_path
        );
    }
    if replace_all {
        Ok((content.replace(target, replacement), indices.len()))
    } else {
        let pos = indices[0];
        let mut out =
            String::with_capacity(content.len().saturating_sub(target.len()) + replacement.len());
        out.push_str(&content[..pos]);
        out.push_str(replacement);
        out.push_str(&content[pos + target.len()..]);
        Ok((out, 1))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RemotePatchLine {
    Context(String),
    Remove(String),
    Add(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RemotePatchHunk {
    header: Option<String>,
    lines: Vec<RemotePatchLine>,
}

#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum RemotePatchOp {
    AddFile {
        path: String,
        content: String,
    },
    DeleteFile {
        path: String,
    },
    UpdateFile {
        path: String,
        move_to: Option<String>,
        hunks: Vec<RemotePatchHunk>,
    },
}

fn parse_structured_patch(raw: &str) -> Result<Vec<RemotePatchOp>> {
    let normalized = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let Some(begin_idx) = lines.iter().position(|l| l.trim() == "*** Begin Patch") else {
        bail!("Patch must start with '*** Begin Patch'");
    };
    let Some(end_rel) = lines[begin_idx + 1..]
        .iter()
        .position(|l| l.trim() == "*** End Patch")
    else {
        bail!("Patch must end with '*** End Patch'");
    };
    let body = &lines[begin_idx + 1..begin_idx + 1 + end_rel];
    let mut ops = Vec::new();
    let mut i = 0usize;

    while i < body.len() {
        let line = body[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        if let Some(path) = line.strip_prefix("*** Add File: ") {
            let path = path.trim().to_string();
            anyhow::ensure!(!path.is_empty(), "'*** Add File:' requires a path");
            i += 1;
            let mut content_lines = Vec::new();
            while i < body.len() && !body[i].starts_with("*** ") {
                let Some(added) = body[i].strip_prefix('+') else {
                    bail!("Add File line in '{path}' must start with '+': {}", body[i]);
                };
                content_lines.push(added.to_string());
                i += 1;
            }
            let mut content = content_lines.join("\n");
            if !content_lines.is_empty() {
                content.push('\n');
            }
            ops.push(RemotePatchOp::AddFile { path, content });
        } else if let Some(path) = line.strip_prefix("*** Delete File: ") {
            let path = path.trim().to_string();
            anyhow::ensure!(!path.is_empty(), "'*** Delete File:' requires a path");
            i += 1;
            ops.push(RemotePatchOp::DeleteFile { path });
        } else if let Some(path) = line.strip_prefix("*** Update File: ") {
            let path = path.trim().to_string();
            anyhow::ensure!(!path.is_empty(), "'*** Update File:' requires a path");
            i += 1;
            let mut move_to = None;
            if i < body.len() {
                if let Some(dest) = body[i].strip_prefix("*** Move to: ") {
                    let dest = dest.trim().to_string();
                    anyhow::ensure!(!dest.is_empty(), "'*** Move to:' requires a path");
                    move_to = Some(dest);
                    i += 1;
                }
            }
            let mut hunks = Vec::new();
            let mut current_header: Option<Option<String>> = None;
            let mut current_lines = Vec::new();
            while i < body.len() && !body[i].starts_with("*** ") {
                let hl = body[i];
                if hl.starts_with("@@") {
                    if let Some(hdr) = current_header.take() {
                        hunks.push(RemotePatchHunk {
                            header: hdr,
                            lines: std::mem::take(&mut current_lines),
                        });
                    }
                    let hint = hl.trim_start_matches('@').trim().to_string();
                    current_header = Some((!hint.is_empty()).then_some(hint));
                    i += 1;
                    continue;
                }
                if hl == "\\ No newline at end of file" {
                    i += 1;
                    continue;
                }
                if current_header.is_none() {
                    current_header = Some(None);
                }
                if let Some(rest) = hl.strip_prefix('+') {
                    current_lines.push(RemotePatchLine::Add(rest.to_string()));
                } else if let Some(rest) = hl.strip_prefix('-') {
                    current_lines.push(RemotePatchLine::Remove(rest.to_string()));
                } else if let Some(rest) = hl.strip_prefix(' ') {
                    current_lines.push(RemotePatchLine::Context(rest.to_string()));
                } else {
                    current_lines.push(RemotePatchLine::Context(hl.to_string()));
                }
                i += 1;
            }
            if let Some(hdr) = current_header.take() {
                hunks.push(RemotePatchHunk {
                    header: hdr,
                    lines: current_lines,
                });
            }
            if hunks.is_empty() && move_to.is_none() {
                bail!("Update File block for '{path}' has no hunks or Move target");
            }
            ops.push(RemotePatchOp::UpdateFile {
                path,
                move_to,
                hunks,
            });
        } else {
            bail!("Unexpected directive inside patch: {line}");
        }
    }
    anyhow::ensure!(!ops.is_empty(), "Patch contained no file operations");
    Ok(ops)
}

fn apply_remote_hunks(path: &str, original: &str, hunks: &[RemotePatchHunk]) -> Result<String> {
    let had_trailing_newline = original.ends_with('\n');
    let normalized = original.replace("\r\n", "\n");
    let mut file_lines: Vec<String> = normalized.lines().map(str::to_string).collect();
    let mut cursor = 0usize;

    for (hunk_idx, hunk) in hunks.iter().enumerate() {
        let expected: Vec<&str> = hunk
            .lines
            .iter()
            .filter_map(|l| match l {
                RemotePatchLine::Context(s) | RemotePatchLine::Remove(s) => Some(s.as_str()),
                RemotePatchLine::Add(_) => None,
            })
            .collect();
        let replacement: Vec<String> = hunk
            .lines
            .iter()
            .filter_map(|l| match l {
                RemotePatchLine::Context(s) | RemotePatchLine::Add(s) => Some(s.clone()),
                RemotePatchLine::Remove(_) => None,
            })
            .collect();

        let match_pos = if expected.is_empty() {
            if let Some(hint) = &hunk.header {
                file_lines
                    .iter()
                    .enumerate()
                    .skip(cursor)
                    .find(|(_, line)| line.contains(hint.as_str()))
                    .map(|(idx, _)| idx + 1)
                    .unwrap_or(file_lines.len())
            } else {
                file_lines.len()
            }
        } else {
            if expected.len() > file_lines.len() {
                bail!(
                    "Hunk #{} failed to match expected context in '{}'",
                    hunk_idx + 1,
                    path
                );
            }
            let max_start = file_lines.len() - expected.len();
            let mut exact = None;
            if cursor <= max_start {
                for pos in cursor..=max_start {
                    if file_lines[pos..pos + expected.len()]
                        .iter()
                        .map(String::as_str)
                        .eq(expected.iter().copied())
                    {
                        exact = Some(pos);
                        break;
                    }
                }
            }
            if let Some(pos) = exact {
                pos
            } else {
                let mut trimmed = Vec::new();
                for pos in 0..=max_start {
                    if file_lines[pos..pos + expected.len()]
                        .iter()
                        .zip(expected.iter())
                        .all(|(a, b)| a.trim() == b.trim())
                    {
                        trimmed.push(pos);
                    }
                }
                if trimmed.len() == 1 {
                    trimmed[0]
                } else {
                    bail!(
                        "Hunk #{} failed to match expected context in '{}'",
                        hunk_idx + 1,
                        path
                    );
                }
            }
        };

        let remove_len = expected.len();
        file_lines.splice(match_pos..match_pos + remove_len, replacement.clone());
        cursor = match_pos + replacement.len();
    }

    let mut out = file_lines.join("\n");
    if (had_trailing_newline || original.is_empty()) && !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

async fn write_remote_file_atomic(
    cfg: &DirectRemoteConfig,
    rel_path: &str,
    content: &str,
) -> Result<()> {
    let q_path = shell_single_quote(rel_path);
    let script = format!(
        "dir=$(dirname -- {q_path}) && mkdir -p -- \"$dir\" && tmp=\"$dir/.cnx-tmp.$$\" && cat > \"$tmp\" && mv -f -- \"$tmp\" {q_path}"
    );
    let _ =
        run_direct_remote_shell_with_input(cfg, &script, Some(content.as_bytes()), 30, 64 * 1024)
            .await?;
    Ok(())
}

async fn read_remote_file_utf8(cfg: &DirectRemoteConfig, rel_path: &str) -> Result<String> {
    let q_path = shell_single_quote(rel_path);
    let bytes =
        run_direct_remote_raw_stdout(cfg, &format!("cat -- {q_path}"), None, 30, 16 * 1024 * 1024)
            .await
            .with_context(|| format!("Failed to read remote file '{rel_path}'"))?;
    String::from_utf8(bytes).with_context(|| format!("Remote file '{rel_path}' is not valid UTF-8"))
}

#[derive(Clone, Copy)]
enum BridgeAction {
    Bash,
    ReadFile,
    WriteFile,
    EditFile,
    ApplyPatch,
    Grep,
    Find,
}

struct DirectRemoteTool {
    name: &'static str,
    action: BridgeAction,
    description: &'static str,
    schema: Value,
    cfg: DirectRemoteConfig,
}

#[async_trait]
impl Tool for DirectRemoteTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        self.description
    }

    fn parameters_schema(&self) -> Value {
        self.schema.clone()
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        match self.action {
            BridgeAction::Bash => {
                let cmd = arguments
                    .get("command")
                    .and_then(|v| v.as_str())
                    .context("Missing 'command'")?;
                let timeout = arguments
                    .get("timeout_secs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(60);
                let out = run_direct_remote_shell(&self.cfg, cmd, timeout).await?;
                Ok(spool_remote_bash_output(&out))
            }
            BridgeAction::ReadFile => {
                let raw_path = arguments
                    .get("path")
                    .and_then(|v| v.as_str())
                    .context("Missing 'path'")?;
                let rel_path = normalize_remote_workspace_path(&self.cfg.remote_workdir, raw_path)?;
                let start = arguments
                    .get("start_line")
                    .or_else(|| arguments.get("offset"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1)
                    .max(1) as usize;
                let end_opt = if let Some(el) = arguments.get("end_line").and_then(|v| v.as_u64()) {
                    Some(el.max(1) as usize)
                } else {
                    arguments
                        .get("limit")
                        .and_then(|v| v.as_u64())
                        .map(|lim| start.saturating_add(lim as usize).saturating_sub(1))
                };
                if let Some(end) = end_opt {
                    anyhow::ensure!(
                        end >= start,
                        "end_line must be greater than or equal to start_line"
                    );
                }
                let content = read_remote_file_utf8(&self.cfg, &rel_path).await?;
                use std::fmt::Write as _;
                let mut out = String::new();
                let mut total_lines = 0usize;
                for (idx, line) in content.lines().enumerate() {
                    let line_no = idx + 1;
                    total_lines = line_no;
                    if line_no < start {
                        continue;
                    }
                    let _ = writeln!(&mut out, "{line_no:4} | {line}");
                    if end_opt.is_some_and(|end| line_no >= end) {
                        break;
                    }
                }
                if start > total_lines && total_lines > 0 {
                    return Ok(format!(
                        "File has only {total_lines} lines (requested start at line {start})"
                    ));
                }
                Ok(out)
            }
            BridgeAction::WriteFile => {
                let raw_path = arguments
                    .get("path")
                    .and_then(|v| v.as_str())
                    .context("Missing 'path'")?;
                let rel_path = normalize_remote_workspace_path(&self.cfg.remote_workdir, raw_path)?;
                anyhow::ensure!(
                    rel_path != ".",
                    "Cannot write_file to workspace directory '.'"
                );
                let content = arguments
                    .get("content")
                    .and_then(|v| v.as_str())
                    .context("Missing 'content'")?;
                write_remote_file_atomic(&self.cfg, &rel_path, content).await?;
                Ok(format!(
                    "Successfully wrote {} bytes to remote '{}'",
                    content.len(),
                    rel_path
                ))
            }
            BridgeAction::EditFile => {
                let raw_path = arguments
                    .get("path")
                    .and_then(|v| v.as_str())
                    .context("Missing 'path'")?;
                let rel_path = normalize_remote_workspace_path(&self.cfg.remote_workdir, raw_path)?;
                let target = arguments
                    .get("target_content")
                    .or_else(|| arguments.get("old_text"))
                    .and_then(|v| v.as_str())
                    .context("Missing 'target_content'")?;
                let replacement = arguments
                    .get("replacement_content")
                    .or_else(|| arguments.get("new_text"))
                    .and_then(|v| v.as_str())
                    .context("Missing 'replacement_content'")?;
                let replace_all = arguments
                    .get("replace_all")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let current = read_remote_file_utf8(&self.cfg, &rel_path).await?;
                let (updated, count) = apply_exact_edit_to_text(
                    &rel_path,
                    &current,
                    target,
                    replacement,
                    replace_all,
                )?;
                write_remote_file_atomic(&self.cfg, &rel_path, &updated).await?;
                Ok(format!(
                    "Successfully replaced {count} occurrence(s) in remote '{rel_path}'"
                ))
            }
            BridgeAction::ApplyPatch => {
                let patch_text = arguments
                    .get("patch")
                    .or_else(|| arguments.get("input"))
                    .and_then(|v| v.as_str())
                    .context("Missing 'patch'")?;
                let ops = parse_structured_patch(patch_text)?;
                enum StagedRemoteOp {
                    Write {
                        rel_path: String,
                        content: String,
                        created: bool,
                    },
                    MoveWrite {
                        src_rel: String,
                        dst_rel: String,
                        content: String,
                    },
                    Delete {
                        rel_path: String,
                    },
                }
                let mut staged = Vec::with_capacity(ops.len());
                // Phase 1: Validate all paths & apply all hunks in memory before mutating remote disk.
                for op in ops {
                    match op {
                        RemotePatchOp::AddFile { path, content } => {
                            let rel =
                                normalize_remote_workspace_path(&self.cfg.remote_workdir, &path)?;
                            anyhow::ensure!(rel != ".", "Invalid Add File target '.'");
                            let q = shell_single_quote(&rel);
                            if run_direct_remote_shell(&self.cfg, &format!("test ! -e -- {q}"), 15)
                                .await
                                .is_err()
                            {
                                bail!("Remote Add File target already exists: {rel}");
                            }
                            staged.push(StagedRemoteOp::Write {
                                rel_path: rel,
                                content,
                                created: true,
                            });
                        }
                        RemotePatchOp::DeleteFile { path } => {
                            let rel =
                                normalize_remote_workspace_path(&self.cfg.remote_workdir, &path)?;
                            anyhow::ensure!(rel != ".", "Invalid Delete File target '.'");
                            let q = shell_single_quote(&rel);
                            run_direct_remote_shell(&self.cfg, &format!("test -f -- {q}"), 15)
                                .await
                                .with_context(|| {
                                    format!("Remote Delete File target not found: {rel}")
                                })?;
                            staged.push(StagedRemoteOp::Delete { rel_path: rel });
                        }
                        RemotePatchOp::UpdateFile {
                            path,
                            move_to,
                            hunks,
                        } => {
                            let src_rel =
                                normalize_remote_workspace_path(&self.cfg.remote_workdir, &path)?;
                            let original = read_remote_file_utf8(&self.cfg, &src_rel).await?;
                            let updated = apply_remote_hunks(&src_rel, &original, &hunks)?;
                            if let Some(dst_raw) = move_to {
                                let dst_rel = normalize_remote_workspace_path(
                                    &self.cfg.remote_workdir,
                                    &dst_raw,
                                )?;
                                staged.push(StagedRemoteOp::MoveWrite {
                                    src_rel,
                                    dst_rel,
                                    content: updated,
                                });
                            } else {
                                staged.push(StagedRemoteOp::Write {
                                    rel_path: src_rel,
                                    content: updated,
                                    created: false,
                                });
                            }
                        }
                    }
                }
                // Phase 2: Commit staged operations to remote host.
                let mut summary = Vec::with_capacity(staged.len());
                for item in staged {
                    match item {
                        StagedRemoteOp::Write {
                            rel_path,
                            content,
                            created,
                        } => {
                            write_remote_file_atomic(&self.cfg, &rel_path, &content).await?;
                            summary.push(format!(
                                "{} {}",
                                if created { "A" } else { "M" },
                                rel_path
                            ));
                        }
                        StagedRemoteOp::MoveWrite {
                            src_rel,
                            dst_rel,
                            content,
                        } => {
                            write_remote_file_atomic(&self.cfg, &dst_rel, &content).await?;
                            if src_rel != dst_rel {
                                let q_src = shell_single_quote(&src_rel);
                                let _ = run_direct_remote_shell(
                                    &self.cfg,
                                    &format!("rm -f -- {q_src}"),
                                    15,
                                )
                                .await?;
                            }
                            summary.push(format!("R {src_rel} -> {dst_rel}"));
                        }
                        StagedRemoteOp::Delete { rel_path } => {
                            let q = shell_single_quote(&rel_path);
                            let _ =
                                run_direct_remote_shell(&self.cfg, &format!("rm -f -- {q}"), 15)
                                    .await?;
                            summary.push(format!("D {rel_path}"));
                        }
                    }
                }
                Ok(format!(
                    "Applied remote patch cleanly to {} file(s):\n{}",
                    summary.len(),
                    summary.join("\n")
                ))
            }
            BridgeAction::Grep => {
                let pat = arguments
                    .get("pattern")
                    .and_then(|v| v.as_str())
                    .context("Missing 'pattern'")?;
                let raw_path = arguments
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or(".");
                let rel_path = normalize_remote_workspace_path(&self.cfg.remote_workdir, raw_path)?;
                let q_pat = shell_single_quote(pat);
                let q_path = shell_single_quote(&rel_path);
                let script = format!("grep -rnE --exclude-dir=.git --exclude-dir=target --exclude-dir=node_modules -e {q_pat} -- {q_path} | head -n 150");
                run_direct_remote_shell(&self.cfg, &script, 30).await
            }
            BridgeAction::Find => {
                let pat = arguments
                    .get("pattern")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let raw_path = arguments
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or(".");
                let rel_path = normalize_remote_workspace_path(&self.cfg.remote_workdir, raw_path)?;
                let safe_path = if rel_path.starts_with('-') {
                    format!("./{rel_path}")
                } else {
                    rel_path
                };
                let q_path = shell_single_quote(&safe_path);
                let name_filter = if pat.trim().is_empty() {
                    String::new()
                } else {
                    format!("-name {}", shell_single_quote(&format!("*{pat}*")))
                };
                let script = format!("find {q_path} -maxdepth 6 -not -path '*/.git*' -not -path '*/target*' {name_filter} | head -n 200");
                run_direct_remote_shell(&self.cfg, &script, 30).await
            }
        }
    }
}

pub fn register_direct_remote_tools(registry: &mut ToolRegistry, cfg: DirectRemoteConfig) {
    // Strip host-local tools that would otherwise execute on the local machine instead of the SSH/container target.
    for local_only in LOCAL_ONLY_HOST_TOOLS {
        registry.remove(local_only);
    }

    let specs: [(&'static str, BridgeAction, &'static str, Value); 7] = [
        (
            "bash",
            BridgeAction::Bash,
            "[Direct SSH/Docker Remote] Execute shell command on remote target.",
            json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string" },
                    "timeout_secs": { "type": "integer" }
                },
                "required": ["command"]
            }),
        ),
        (
            "read_file",
            BridgeAction::ReadFile,
            "[Direct SSH/Docker Remote] Read file lines on remote target (1-indexed start_line/end_line).",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "start_line": { "type": "integer" },
                    "end_line": { "type": "integer" },
                    "offset": { "type": "integer" },
                    "limit": { "type": "integer" }
                },
                "required": ["path"]
            }),
        ),
        (
            "write_file",
            BridgeAction::WriteFile,
            "[Direct SSH/Docker Remote] Atomically write file inside remote workspace.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string" }
                },
                "required": ["path", "content"]
            }),
        ),
        (
            "edit_file",
            BridgeAction::EditFile,
            "[Direct SSH/Docker Remote] Replace exact target_content with replacement_content inside remote workspace.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "target_content": { "type": "string" },
                    "replacement_content": { "type": "string" },
                    "replace_all": { "type": "boolean" }
                },
                "required": ["path", "target_content", "replacement_content"]
            }),
        ),
        (
            "apply_patch",
            BridgeAction::ApplyPatch,
            "[Direct SSH/Docker Remote] Apply a structured multi-file patch (*** Begin Patch ... *** End Patch) atomically on the remote target.",
            json!({
                "type": "object",
                "properties": {
                    "patch": { "type": "string" }
                },
                "required": ["patch"]
            }),
        ),
        (
            "grep",
            BridgeAction::Grep,
            "[Direct SSH/Docker Remote] Search file contents on remote target.",
            json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string" },
                    "path": { "type": "string" }
                },
                "required": ["pattern"]
            }),
        ),
        (
            "find",
            BridgeAction::Find,
            "[Direct SSH/Docker Remote] List files on remote target.",
            json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string" },
                    "path": { "type": "string" }
                }
            }),
        ),
    ];
    for (name, action, description, schema) in specs {
        registry.register(Arc::new(DirectRemoteTool {
            name,
            action,
            description,
            schema,
            cfg: cfg.clone(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DummyHostTool(&'static str);
    #[async_trait]
    impl Tool for DummyHostTool {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            "dummy"
        }
        fn parameters_schema(&self) -> Value {
            json!({})
        }
        async fn execute(&self, _: Value) -> Result<String> {
            Ok("local".into())
        }
    }

    #[test]
    fn builds_ssh_multiplexed_and_docker_exec_commands_safely() {
        let ssh_cfg = DirectRemoteConfig {
            enabled: true,
            mode: DirectRemoteMode::Ssh,
            target: "ubuntu@devbox".into(),
            remote_workdir: "/srv/my'app".into(),
            ssh_port: 2222,
            identity_file: "~/.ssh/id_ed25519".into(),
            ssh_multiplex: true,
        };
        let (bin, args) = build_remote_shell_command(&ssh_cfg, "cargo test").unwrap();
        assert_eq!(bin, "ssh");
        assert!(args.contains(&"-p".to_string()));
        assert!(args.contains(&"2222".to_string()));
        #[cfg(unix)]
        {
            assert!(args.iter().any(|a| a == "ControlMaster=auto"));
            assert!(args.iter().any(|a| a.starts_with("ControlPath=")));
            assert!(args.iter().any(|a| a == "ControlPersist=600"));
        }
        let sep_idx = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(args[sep_idx + 1], "ubuntu@devbox");
        assert!(args
            .iter()
            .any(|a| a.contains("cd '/srv/my'\\''app' && cargo test")));

        let bad_ssh = DirectRemoteConfig {
            target: "-oProxyCommand=id".into(),
            ..ssh_cfg.clone()
        };
        assert!(build_remote_shell_command(&bad_ssh, "ls").is_err());

        let docker_cfg = DirectRemoteConfig {
            enabled: true,
            mode: DirectRemoteMode::DockerExec,
            target: "devcontainer-rust".into(),
            remote_workdir: "/workspace".into(),
            ssh_port: 22,
            identity_file: String::new(),
            ssh_multiplex: false,
        };
        assert!(build_remote_shell_command(
            &DirectRemoteConfig {
                target: "-e".into(),
                ..docker_cfg.clone()
            },
            "ls"
        )
        .is_err());
        let (bin_d, args_d) = build_remote_shell_command(&docker_cfg, "ls -la").unwrap();
        assert_eq!(bin_d, "docker");
        assert_eq!(
            args_d,
            vec![
                "exec",
                "-w",
                "/workspace",
                "devcontainer-rust",
                "sh",
                "-lc",
                "ls -la"
            ]
        );
    }

    #[test]
    fn remote_workspace_path_guard_blocks_traversal_and_normalizes_in_bounds_paths() {
        assert_eq!(
            normalize_remote_workspace_path("/srv/app", "src/./lib.rs").unwrap(),
            "src/lib.rs"
        );
        assert_eq!(
            normalize_remote_workspace_path("/srv/app", "src/sub/../main.rs").unwrap(),
            "src/main.rs"
        );
        assert_eq!(
            normalize_remote_workspace_path("/srv/app", "/srv/app/crates/a.rs").unwrap(),
            "crates/a.rs"
        );
        assert!(normalize_remote_workspace_path("/srv/app", "../etc/passwd").is_err());
        assert!(normalize_remote_workspace_path("/srv/app", "src/../../outside").is_err());
        assert!(normalize_remote_workspace_path("/srv/app", "/etc/shadow").is_err());
        assert!(normalize_remote_workspace_path("/srv/app", "/srv/app2/file.rs").is_err());
    }

    #[test]
    fn register_direct_remote_tools_adds_edit_and_patch_and_strips_host_local_tools() {
        let mut reg = ToolRegistry::new();
        for host_tool in [
            "exec_command",
            "write_stdin",
            "lsp_definition",
            "semantic_search",
            "todo",
        ] {
            reg.register(Arc::new(DummyHostTool(host_tool)));
        }
        register_direct_remote_tools(&mut reg, DirectRemoteConfig::default());

        for expected in [
            "bash",
            "read_file",
            "write_file",
            "edit_file",
            "apply_patch",
            "grep",
            "find",
            "todo",
        ] {
            assert!(reg.get(expected).is_some(), "missing {expected}");
        }
        for stripped in [
            "exec_command",
            "write_stdin",
            "lsp_definition",
            "semantic_search",
        ] {
            assert!(reg.get(stripped).is_none(), "{stripped} should be stripped");
        }
    }

    #[test]
    fn pure_rust_remote_edit_and_patch_helpers_transform_cleanly() {
        let (edited, cnt) =
            apply_exact_edit_to_text("a.rs", "fn a() {\n  1\n}\n", "  1", "  42", false).unwrap();
        assert_eq!(cnt, 1);
        assert_eq!(edited, "fn a() {\n  42\n}\n");
        assert!(apply_exact_edit_to_text("a.rs", "x\nx\n", "x", "y", false).is_err());
        let (all, cnt_all) = apply_exact_edit_to_text("a.rs", "x\nx\n", "x", "y", true).unwrap();
        assert_eq!(cnt_all, 2);
        assert_eq!(all, "y\ny\n");

        let ops = parse_structured_patch(
            "*** Begin Patch\n*** Update File: src/lib.rs\n@@\n fn run() {\n-    old();\n+    new();\n }\n*** End Patch",
        )
        .unwrap();
        assert_eq!(ops.len(), 1);
        if let RemotePatchOp::UpdateFile { path, hunks, .. } = &ops[0] {
            let out = apply_remote_hunks(path, "fn run() {\n    old();\n}\n", hunks).unwrap();
            assert_eq!(out, "fn run() {\n    new();\n}\n");
        } else {
            panic!("expected UpdateFile");
        }
    }

    #[test]
    fn parses_concrete_ssh_config_host_aliases() {
        let sample = "\
Host *
    ServerAliveInterval 30

Host dev-gpu staging-box *.internal !bad
    HostName 10.20.1.8
    User ubuntu
    Port 2222
    IdentityFile ~/.ssh/id_ed25519_gpu
";
        let hosts = parse_ssh_config_str(sample);
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0].alias, "dev-gpu");
        assert_eq!(hosts[0].hostname.as_deref(), Some("10.20.1.8"));
        assert_eq!(hosts[0].user.as_deref(), Some("ubuntu"));
        assert_eq!(hosts[0].port, Some(2222));
        assert_eq!(
            hosts[0].identity_file.as_deref(),
            Some("~/.ssh/id_ed25519_gpu")
        );
        assert_eq!(hosts[1].alias, "staging-box");
    }
}
