use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use cnx_protocol::tool::{Tool, ToolRegistry};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectRemoteConfig {
    pub enabled: bool,
    pub mode: DirectRemoteMode,
    /// SSH host (e.g. `dev@10.0.0.5`) or running Docker container name/ID.
    pub target: String,
    pub remote_workdir: String,
    pub ssh_port: u16,
    pub identity_file: String,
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
        }
    }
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
            let mut args = vec![
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=10".to_string(),
            ];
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
    run_direct_remote_shell_with_input(cfg, remote_cmd, None, timeout_secs, 2 * 1024 * 1024).await
}

pub async fn test_direct_remote_connection(cfg: &DirectRemoteConfig) -> Result<String> {
    let out = run_direct_remote_shell(cfg, "pwd && uname -a", 15).await?;
    Ok(out.trim().to_string())
}

#[derive(Clone, Copy)]
enum BridgeAction {
    Bash,
    ReadFile,
    WriteFile,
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
                run_direct_remote_shell(&self.cfg, cmd, timeout).await
            }
            BridgeAction::ReadFile => {
                let path = arguments
                    .get("path")
                    .and_then(|v| v.as_str())
                    .context("Missing 'path'")?;
                let offset = arguments
                    .get("offset")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1)
                    .max(1);
                let limit = arguments
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(400);
                let end = offset.saturating_add(limit).saturating_sub(1);
                let q = shell_single_quote(path);
                let script = format!("nl -ba -- {q} | sed -n '{offset},{end}p'");
                run_direct_remote_shell(&self.cfg, &script, 30).await
            }
            BridgeAction::WriteFile => {
                let path = arguments
                    .get("path")
                    .and_then(|v| v.as_str())
                    .context("Missing 'path'")?;
                let content = arguments
                    .get("content")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let q_path = shell_single_quote(path);
                let script = format!(
                    "mkdir -p -- \"$(dirname -- {q_path})\" && cat > {q_path} && echo 'Wrote file'"
                );
                run_direct_remote_shell_with_input(
                    &self.cfg,
                    &script,
                    Some(content.as_bytes()),
                    30,
                    64 * 1024,
                )
                .await
            }
            BridgeAction::Grep => {
                let pat = arguments
                    .get("pattern")
                    .and_then(|v| v.as_str())
                    .context("Missing 'pattern'")?;
                let path = arguments
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or(".");
                let q_pat = shell_single_quote(pat);
                let q_path = shell_single_quote(path);
                let script = format!("grep -rnE --exclude-dir=.git --exclude-dir=target --exclude-dir=node_modules -e {q_pat} -- {q_path} | head -n 100");
                run_direct_remote_shell(&self.cfg, &script, 30).await
            }
            BridgeAction::Find => {
                let pat = arguments
                    .get("pattern")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let path = arguments
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or(".")
                    .trim();
                let safe_path = if path.is_empty() {
                    ".".to_string()
                } else if path.starts_with('-') {
                    format!("./{path}")
                } else {
                    path.to_string()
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
    let prefix = cfg.mode.label();
    let specs: [(&'static str, BridgeAction, &'static str, Value); 5] = [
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
            "[Direct SSH/Docker Remote] Read file lines on remote target.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "offset": { "type": "integer" },
                    "limit": { "type": "integer" }
                },
                "required": ["path"]
            }),
        ),
        (
            "write_file",
            BridgeAction::WriteFile,
            "[Direct SSH/Docker Remote] Write file on remote target.",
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
    let _ = prefix;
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

    #[test]
    fn builds_ssh_and_docker_exec_commands_safely() {
        let ssh_cfg = DirectRemoteConfig {
            enabled: true,
            mode: DirectRemoteMode::Ssh,
            target: "ubuntu@devbox".into(),
            remote_workdir: "/srv/my'app".into(),
            ssh_port: 2222,
            identity_file: "~/.ssh/id_ed25519".into(),
        };
        let (bin, args) = build_remote_shell_command(&ssh_cfg, "cargo test").unwrap();
        assert_eq!(bin, "ssh");
        assert!(args.contains(&"-p".to_string()));
        assert!(args.contains(&"2222".to_string()));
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
}
