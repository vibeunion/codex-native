use crate::tools::{Tool, ToolRegistry};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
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

pub fn build_remote_shell_command(
    cfg: &DirectRemoteConfig,
    remote_cmd: &str,
) -> Result<(String, Vec<String>)> {
    let target = cfg.target.trim();
    anyhow::ensure!(!target.is_empty(), "Direct remote target (host or container) must not be empty");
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
                args.push("-i".to_string());
                args.push(cfg.identity_file.trim().to_string());
            }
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
                args.push("-w".to_string());
                args.push(workdir.to_string());
            }
            args.push(target.to_string());
            args.push("sh".to_string());
            args.push("-lc".to_string());
            args.push(remote_cmd.to_string());
            Ok(("docker".into(), args))
        }
    }
}

pub async fn run_direct_remote_shell(
    cfg: &DirectRemoteConfig,
    remote_cmd: &str,
    timeout_secs: u64,
) -> Result<String> {
    let (bin, args) = build_remote_shell_command(cfg, remote_cmd)?;
    let fut = Command::new(&bin)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs.clamp(5, 600)), fut)
        .await
        .context("Direct remote command timed out")??;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let combined = format!("{stdout}{stderr}");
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
                let offset = arguments.get("offset").and_then(|v| v.as_u64()).unwrap_or(1).max(1);
                let limit = arguments.get("limit").and_then(|v| v.as_u64()).unwrap_or(400);
                let end = offset.saturating_add(limit).saturating_sub(1);
                let q = shell_single_quote(path);
                let script = format!("nl -ba {q} | sed -n '{offset},{end}p'");
                run_direct_remote_shell(&self.cfg, &script, 30).await
            }
            BridgeAction::WriteFile => {
                let path = arguments
                    .get("path")
                    .and_then(|v| v.as_str())
                    .context("Missing 'path'")?;
                let content = arguments.get("content").and_then(|v| v.as_str()).unwrap_or("");
                let encoded = B64.encode(content.as_bytes());
                let q_path = shell_single_quote(path);
                let q_b64 = shell_single_quote(&encoded);
                let script = format!(
                    "mkdir -p \"$(dirname {q_path})\" && printf %s {q_b64} | base64 -d > {q_path} && echo 'Wrote file'"
                );
                run_direct_remote_shell(&self.cfg, &script, 30).await
            }
            BridgeAction::Grep => {
                let pat = arguments
                    .get("pattern")
                    .and_then(|v| v.as_str())
                    .context("Missing 'pattern'")?;
                let path = arguments.get("path").and_then(|v| v.as_str()).unwrap_or(".");
                let q_pat = shell_single_quote(pat);
                let q_path = shell_single_quote(path);
                let script = format!("grep -rnE --exclude-dir=.git --exclude-dir=target --exclude-dir=node_modules {q_pat} {q_path} | head -n 100");
                run_direct_remote_shell(&self.cfg, &script, 30).await
            }
            BridgeAction::Find => {
                let pat = arguments.get("pattern").and_then(|v| v.as_str()).unwrap_or("");
                let path = arguments.get("path").and_then(|v| v.as_str()).unwrap_or(".");
                let q_path = shell_single_quote(path);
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
        assert!(args.iter().any(|a| a.contains("cd '/srv/my'\\''app' && cargo test")));

        let docker_cfg = DirectRemoteConfig {
            enabled: true,
            mode: DirectRemoteMode::DockerExec,
            target: "devcontainer-rust".into(),
            remote_workdir: "/workspace".into(),
            ssh_port: 22,
            identity_file: String::new(),
        };
        let (bin_d, args_d) = build_remote_shell_command(&docker_cfg, "ls -la").unwrap();
        assert_eq!(bin_d, "docker");
        assert_eq!(args_d, vec!["exec", "-w", "/workspace", "devcontainer-rust", "sh", "-lc", "ls -la"]);
    }
}
