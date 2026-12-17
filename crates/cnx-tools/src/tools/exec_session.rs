//! Agent tools for persistent interactive PTY / background commands:
//! - `exec_command`
//! - `write_stdin`
//! - `stop_process`

use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

use super::{Tool, ToolExecutionOutput, WorkspacePath};
use cnx_providers::codex_config::CodexShellEnvPolicy;
use cnx_sandbox::process_manager::{ExecCommandOutput, ProcessManager};
use cnx_sandbox::sandbox::SandboxConfig;

fn format_exec_output(out: &ExecCommandOutput) -> String {
    let status_line = if out.running {
        format!(
            "Process `{}` is STILL RUNNING (pass session_id=\"{}\" to `write_stdin` to interact/poll, or `stop_process` to terminate).",
            out.session_id, out.session_id
        )
    } else {
        format!(
            "Process `{}` exited with code {}.",
            out.session_id,
            out.exit_code.unwrap_or(-1)
        )
    };
    if out.output.trim().is_empty() {
        format!("{status_line}\n(no new output)")
    } else {
        format!("{status_line}\n\n{}", out.output)
    }
}

pub struct ExecCommandTool {
    workspace_dir: PathBuf,
    manager: Arc<ProcessManager>,
    sandbox: SandboxConfig,
    env_policy: CodexShellEnvPolicy,
}

impl ExecCommandTool {
    pub fn new(workspace_dir: PathBuf, manager: Arc<ProcessManager>) -> Self {
        Self::with_sandbox_and_policy(
            workspace_dir,
            manager,
            SandboxConfig::default(),
            CodexShellEnvPolicy::default(),
        )
    }

    pub fn with_sandbox_and_policy(
        workspace_dir: PathBuf,
        manager: Arc<ProcessManager>,
        sandbox: SandboxConfig,
        env_policy: CodexShellEnvPolicy,
    ) -> Self {
        Self {
            workspace_dir,
            manager,
            sandbox,
            env_policy,
        }
    }

    async fn run_exec_inner(
        &self,
        arguments: Value,
        stream_tx: Option<tokio::sync::mpsc::Sender<String>>,
    ) -> Result<String> {
        let spec = cnx_sandbox::parse_shell_or_direct_arguments(&arguments)?;
        let tty = arguments
            .get("tty")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let background = arguments
            .get("background")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let yield_time_ms = arguments.get("yield_time_ms").and_then(|v| v.as_u64());
        let cwd = match arguments
            .get("workdir")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(rel) => WorkspacePath::new(&self.workspace_dir).existing(rel)?,
            None => self.workspace_dir.clone(),
        };

        let out = self
            .manager
            .exec_spec_streaming(
                &cwd,
                &spec,
                tty,
                background,
                yield_time_ms,
                Some(&self.sandbox),
                Some(&self.env_policy),
                stream_tx,
            )
            .await?;

        if !out.running && out.exit_code.unwrap_or(0) != 0 && !background && !tty {
            bail!("{}", format_exec_output(&out));
        }
        Ok(format_exec_output(&out))
    }
}

#[async_trait]
impl Tool for ExecCommandTool {
    fn name(&self) -> &str {
        "exec_command"
    }

    fn description(&self) -> &str {
        "Run an external program (`program` + `args` Direct argv) or Bash command (`command`) inside a persistent PTY or background session and return incremental output plus a session_id for follow-up interaction via `write_stdin` or termination via `stop_process`."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Bash command string to run (optional when `program` is provided)"
                },
                "program": {
                    "type": "string",
                    "description": "Executable name or path to spawn directly without shell escaping"
                },
                "args": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Literal argument vector passed to `program`"
                },
                "tty": {
                    "type": "boolean",
                    "description": "Allocate a pseudo-TTY for interactive prompts, REPLs, or TUI tools (default false)"
                },
                "background": {
                    "type": "boolean",
                    "description": "Return quickly after initial output instead of waiting up to 10s (default false)"
                },
                "yield_time_ms": {
                    "type": "integer",
                    "description": "How long to wait in milliseconds before returning control (50..30000)"
                },
                "workdir": {
                    "type": "string",
                    "description": "Optional working directory relative to workspace root"
                }
            }
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        self.run_exec_inner(arguments, None).await
    }

    async fn execute_streaming(
        &self,
        arguments: Value,
        stream_tx: Option<tokio::sync::mpsc::Sender<String>>,
    ) -> Result<ToolExecutionOutput> {
        let text = self.run_exec_inner(arguments, stream_tx).await?;
        Ok(ToolExecutionOutput::text(text))
    }
}

pub struct WriteStdinTool {
    manager: Arc<ProcessManager>,
}

impl WriteStdinTool {
    pub fn new(manager: Arc<ProcessManager>) -> Self {
        Self { manager }
    }
}

#[async_trait]
impl Tool for WriteStdinTool {
    fn name(&self) -> &str {
        "write_stdin"
    }

    fn description(&self) -> &str {
        "Send input characters (including newlines like `\\n`) to a running `exec_command` session, or poll for new incremental output by passing empty chars."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "session_id": {
                    "type": "string",
                    "description": "Process session_id returned by `exec_command`"
                },
                "chars": {
                    "type": "string",
                    "description": "Characters to write to stdin (default empty, which just polls output)"
                },
                "yield_time_ms": {
                    "type": "integer",
                    "description": "Milliseconds to wait for incremental output after writing (50..15000)"
                }
            },
            "required": ["session_id"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let session_id = arguments
            .get("session_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing required 'session_id' argument"))?;
        let chars = arguments
            .get("chars")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let yield_time_ms = arguments.get("yield_time_ms").and_then(|v| v.as_u64());
        let out = self
            .manager
            .write_stdin(session_id, chars, yield_time_ms)
            .await?;
        Ok(format_exec_output(&out))
    }
}

pub struct StopProcessTool {
    manager: Arc<ProcessManager>,
}

impl StopProcessTool {
    pub fn new(manager: Arc<ProcessManager>) -> Self {
        Self { manager }
    }
}

#[async_trait]
impl Tool for StopProcessTool {
    fn name(&self) -> &str {
        "stop_process"
    }

    fn description(&self) -> &str {
        "List or stop persistent background/PTY processes started by `exec_command`."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "session_id": {
                    "type": "string",
                    "description": "Process session_id to terminate"
                },
                "list": {
                    "type": "boolean",
                    "description": "When true, return JSON status of all tracked processes instead of stopping one"
                }
            }
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        if arguments
            .get("list")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            let snaps = self.manager.list_processes();
            return Ok(serde_json::to_string_pretty(&snaps)?);
        }
        let session_id = arguments
            .get("session_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Provide `session_id` or `list: true`"))?;
        self.manager.stop_process(session_id).await
    }
}
