use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::time::timeout;

use super::Tool;

#[cfg(unix)]
struct ProcessGroup {
    id: u32,
    armed: bool,
}

#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        // The child creates its own group; cancellation must also stop its descendants.
        if self.armed && self.id > 0 {
            unsafe {
                libc::kill(-(self.id as i32), libc::SIGKILL);
            }
        }
    }
}

#[cfg(windows)]
struct ProcessGroup {
    id: u32,
    armed: bool,
}

#[cfg(windows)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if self.armed && self.id > 0 {
            cnx_protocol::process::kill_windows_process_tree(self.id);
        }
    }
}

pub struct BashTool {
    workspace_dir: PathBuf,
    sandbox: cnx_sandbox::sandbox::SandboxConfig,
    env_policy: cnx_providers::codex_config::CodexShellEnvPolicy,
}

impl BashTool {
    pub fn new(workspace_dir: PathBuf) -> Self {
        Self {
            workspace_dir,
            sandbox: cnx_sandbox::sandbox::SandboxConfig::default(),
            env_policy: cnx_providers::codex_config::CodexShellEnvPolicy::default(),
        }
    }

    pub fn with_sandbox(
        workspace_dir: PathBuf,
        sandbox: cnx_sandbox::sandbox::SandboxConfig,
    ) -> Self {
        Self::with_sandbox_and_policy(
            workspace_dir,
            sandbox,
            cnx_providers::codex_config::CodexShellEnvPolicy::default(),
        )
    }

    pub fn with_sandbox_and_env(
        workspace_dir: PathBuf,
        sandbox: cnx_sandbox::sandbox::SandboxConfig,
        extra_env: HashMap<String, String>,
    ) -> Self {
        Self::with_sandbox_and_policy(
            workspace_dir,
            sandbox,
            cnx_providers::codex_config::CodexShellEnvPolicy {
                set: extra_env,
                ..Default::default()
            },
        )
    }

    pub fn with_sandbox_and_policy(
        workspace_dir: PathBuf,
        sandbox: cnx_sandbox::sandbox::SandboxConfig,
        env_policy: cnx_providers::codex_config::CodexShellEnvPolicy,
    ) -> Self {
        Self {
            workspace_dir,
            sandbox,
            env_policy,
        }
    }

    fn summarize_parsed_command(parsed: &cnx_sandbox::ShellOrDirectCommand) -> String {
        match parsed {
            cnx_sandbox::ShellOrDirectCommand::Shell(cmd) => cmd.clone(),
            cnx_sandbox::ShellOrDirectCommand::Direct(direct) => {
                if direct.args.is_empty() {
                    direct.program.clone()
                } else {
                    format!("{} {}", direct.program, direct.args.join(" "))
                }
            }
        }
    }

    fn read_referenced_script_body(
        workspace_dir: &std::path::Path,
        parsed: &cnx_sandbox::ShellOrDirectCommand,
    ) -> Option<String> {
        use std::io::Read;
        const SCRIPT_EXTS: &[&str] = &[".py", ".ps1", ".sh", ".mjs", ".js", ".cmd", ".bat"];
        let tokens: Vec<String> = match parsed {
            cnx_sandbox::ShellOrDirectCommand::Direct(direct) => direct.args.clone(),
            cnx_sandbox::ShellOrDirectCommand::Shell(cmd) => cmd
                .split_whitespace()
                .map(|t| t.trim_matches('"').trim_matches('\'').to_string())
                .collect(),
        };
        for tok in tokens {
            let lower = tok.to_ascii_lowercase();
            if !SCRIPT_EXTS.iter().any(|ext| lower.ends_with(ext)) {
                continue;
            }
            let candidate = std::path::Path::new(&tok);
            let resolved = if candidate.is_absolute() {
                candidate.to_path_buf()
            } else {
                workspace_dir.join(candidate)
            };
            if let Ok(file) = std::fs::File::open(&resolved) {
                let mut body = String::new();
                if file.take(65_536).read_to_string(&mut body).is_ok() && !body.is_empty() {
                    return Some(body);
                }
            }
        }
        None
    }

    async fn run_command_inner(
        &self,
        arguments: Value,
        stream_tx: Option<tokio::sync::mpsc::Sender<String>>,
    ) -> Result<String> {
        let parsed = cnx_sandbox::parse_shell_or_direct_arguments(&arguments)?;

        match &parsed {
            cnx_sandbox::ShellOrDirectCommand::Direct(direct)
                if cnx_protocol::git_env::is_direct_git_program(&direct.program)
                    && !std::path::Path::new(&direct.program).is_file()
                    && !cnx_protocol::git_env::probe_host_git_status().is_installed() =>
            {
                bail!(
                    "{}",
                    cnx_protocol::git_env::format_missing_git_preflight_error(
                        &Self::summarize_parsed_command(&parsed)
                    )
                );
            }
            cnx_sandbox::ShellOrDirectCommand::Shell(command_str)
                if cnx_protocol::git_env::shell_command_directly_invokes_git(command_str)
                    && !cnx_protocol::git_env::probe_host_git_status().is_installed() =>
            {
                bail!(
                    "{}",
                    cnx_protocol::git_env::format_missing_git_preflight_error(command_str)
                );
            }
            _ => {}
        }

        let timeout_secs = arguments
            .get("timeout_secs")
            .and_then(|v| v.as_u64())
            .unwrap_or(60)
            .clamp(1, 600);

        let proxy_guard = if self.sandbox.allow_network
            && !self.sandbox.allowed_domains.is_empty()
            && self.sandbox.mode != cnx_sandbox::sandbox::SandboxMode::FullAccess
        {
            Some(
                cnx_sandbox::network_guard::DomainFilterProxy::start(
                    self.sandbox.allowed_domains.clone(),
                )
                .await?,
            )
        } else {
            None
        };

        let mut cmd = match &parsed {
            cnx_sandbox::ShellOrDirectCommand::Shell(command_str) => {
                cnx_sandbox::sandbox::build_sandboxed_shell_command_with_proxy(
                    &self.workspace_dir,
                    command_str,
                    self.sandbox.clone(),
                    proxy_guard.as_ref().map(|p| p.port()),
                )
            }
            cnx_sandbox::ShellOrDirectCommand::Direct(direct) => {
                cnx_sandbox::sandbox::build_sandboxed_direct_command_with_proxy(
                    &self.workspace_dir,
                    direct,
                    self.sandbox.clone(),
                    proxy_guard.as_ref().map(|p| p.port()),
                )
            }
        };
        cnx_sandbox::sandbox::apply_env_policy_preserving_sandbox(&mut cmd, &self.env_policy);
        if let Some(proxy) = &proxy_guard {
            let proxy_url = proxy.proxy_url();
            cmd.env("HTTP_PROXY", &proxy_url)
                .env("HTTPS_PROXY", &proxy_url)
                .env("ALL_PROXY", &proxy_url)
                .env("http_proxy", &proxy_url)
                .env("https_proxy", &proxy_url)
                .env("NO_PROXY", "localhost,127.0.0.1")
                .env("no_proxy", "localhost,127.0.0.1");
        }
        cnx_protocol::process::hide_std_console_window(cmd.as_std_mut());
        cmd.kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                let summary = Self::summarize_parsed_command(&parsed);
                if err.kind() == std::io::ErrorKind::NotFound
                    && cnx_protocol::git_env::looks_like_missing_git_failure(
                        &summary,
                        None,
                        &err.to_string(),
                        cnx_protocol::git_env::probe_host_git_status().is_installed(),
                    )
                {
                    bail!(
                        "{err}\n{}",
                        cnx_protocol::git_env::format_missing_git_hint_line()
                    );
                }
                return Err(err.into());
            }
        };
        let _proxy_keepalive = proxy_guard;
        #[cfg(any(unix, windows))]
        let mut group = ProcessGroup {
            id: child.id().unwrap_or(0),
            armed: true,
        };
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let tx_out = stream_tx.clone();
        let tx_err = stream_tx;

        async fn read_stream<R: tokio::io::AsyncRead + Unpin>(
            mut pipe: Option<R>,
            tx: Option<tokio::sync::mpsc::Sender<String>>,
            is_err: bool,
        ) -> Vec<u8> {
            const MAX_BASH_STREAM_BYTES: usize = 4 * 1024 * 1024;
            let mut buf = Vec::new();
            let mut truncated = false;
            let Some(ref mut reader) = pipe else {
                return buf;
            };
            let mut decoder = cnx_sandbox::encoding::StreamingOutputDecoder::new();
            let mut chunk = [0u8; 4096];
            loop {
                match reader.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if buf.len() < MAX_BASH_STREAM_BYTES {
                            let keep = n.min(MAX_BASH_STREAM_BYTES - buf.len());
                            buf.extend_from_slice(&chunk[..keep]);
                            if keep < n {
                                truncated = true;
                            }
                        } else {
                            truncated = true;
                        }
                        if let Some(ref sender) = tx {
                            let text = decoder.push(&chunk[..n]);
                            if !text.is_empty() {
                                let formatted = if is_err {
                                    format!("[stderr] {text}")
                                } else {
                                    text
                                };
                                let _ = sender.try_send(formatted);
                            }
                        }
                    }
                }
            }
            if let Some(ref sender) = tx {
                let tail = decoder.finish();
                if !tail.is_empty() {
                    let formatted = if is_err {
                        format!("[stderr] {tail}")
                    } else {
                        tail
                    };
                    let _ = sender.try_send(formatted);
                }
            }
            if truncated {
                buf.extend_from_slice(b"\n...[output truncated at 4 MiB]");
            }
            buf
        }

        let run_future = async {
            let (status, stdout_bytes, stderr_bytes) = tokio::join!(
                child.wait(),
                read_stream(stdout_pipe, tx_out, false),
                read_stream(stderr_pipe, tx_err, true),
            );
            Ok::<_, std::io::Error>((status?, stdout_bytes, stderr_bytes))
        };

        let (status, stdout_bytes, stderr_bytes) = match timeout(
            Duration::from_secs(timeout_secs),
            run_future,
        )
        .await
        {
            Ok(res) => {
                #[cfg(any(unix, windows))]
                {
                    group.armed = false;
                }
                res?
            }
            Err(_) => {
                #[cfg(windows)]
                if group.armed && group.id > 0 {
                    group.armed = false;
                    cnx_protocol::process::kill_windows_process_tree(group.id);
                }
                bail!(
                    "Command timed out after {} seconds\n[hint: do not retry the identical broad scan or monolithic script; narrow the target path/filter or split into smaller steps]",
                    timeout_secs
                )
            }
        };

        let stdout = cnx_sandbox::encoding::decode_process_output(&stdout_bytes);
        let stderr = cnx_sandbox::encoding::decode_process_output(&stderr_bytes);

        let mut res = String::new();
        if !stdout.is_empty() {
            res.push_str(&stdout);
        }
        if !stderr.is_empty() {
            if !res.is_empty() {
                res.push('\n');
            }
            res.push_str("[stderr]: ");
            res.push_str(&stderr);
        }

        if !status.success() {
            let code = status.code().unwrap_or(-1);
            let lower = res.to_ascii_lowercase();
            let perm_denied = lower.contains("access is denied")
                || lower.contains("permission denied")
                || lower.contains("os error 5")
                || res.contains("拒绝访问");
            if perm_denied {
                if self.sandbox.mode == cnx_sandbox::sandbox::SandboxMode::ReadOnly {
                    res.push_str("\n[hint: command ran under SandboxMode::ReadOnly; filesystem writes are blocked by the active read-only sandbox policy]");
                } else if cnx_protocol::paths::is_current_process_low_integrity() {
                    res.push_str("\n[hint: host process token is running at Windows Low Integrity (S-1-16-4096 MIC No-Write-Up); fixing the application install directory integrity label `(OI)(CI)M` from an elevated Administrator prompt is required]");
                }
            }
            let cmd_summary = Self::summarize_parsed_command(&parsed);
            let script_body = Self::read_referenced_script_body(&self.workspace_dir, &parsed);
            if cnx_protocol::git_env::looks_like_missing_git_failure(
                &cmd_summary,
                script_body.as_deref(),
                &res,
                cnx_protocol::git_env::probe_host_git_status().is_installed(),
            ) {
                res.push('\n');
                res.push_str(&cnx_protocol::git_env::format_missing_git_hint_line());
            }
            bail!("{}\n[process exited with code {}]", res, code);
        }

        if res.trim().is_empty() {
            Ok("(command completed with no output)".to_string())
        } else {
            Ok(res)
        }
    }
}

#[async_trait]
impl Tool for BashTool {
    fn name(&self) -> &str {
        "bash"
    }

    fn description(&self) -> &str {
        "Execute an external program directly via `program` + `args` (Direct argv spawn, zero shell escaping) or run a Bash command string via `command` inside the workspace directory (uses POSIX Bash across macOS/Linux and embedded pure-Rust Bash + Coreutils on Windows; never wrap routine commands in `powershell -Command`)."
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Bash command script string (for pipelines `|`, `&&`, redirections, `$(...)`, or heredocs `<< 'EOF'`). Optional when `program` is provided."
                },
                "program": {
                    "type": "string",
                    "description": "Preferred for single external binaries (`git`, `cargo`, `python`, `node`, `npm`, `rg`): executable name or path spawned directly via OS argv without any shell quoting or escaping."
                },
                "args": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Literal argument vector passed directly to `program` when using Direct argv spawn."
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Optional timeout in seconds (default 60)",
                    "default": 60
                }
            }
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        self.run_command_inner(arguments, None).await
    }

    async fn execute_streaming(
        &self,
        arguments: Value,
        stream_tx: Option<tokio::sync::mpsc::Sender<String>>,
    ) -> Result<super::ToolExecutionOutput> {
        let text = self.run_command_inner(arguments, stream_tx).await?;
        Ok(super::ToolExecutionOutput::text(text))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn nonzero_exit_is_a_tool_failure() {
        let directory = tempfile::tempdir().unwrap();
        let tool = BashTool::new(directory.path().into());
        let error = tool
            .execute(serde_json::json!({"command":"printf failure >&2; exit 7"}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("failure"));
        assert!(error.to_string().contains("code 7"));
    }

    #[tokio::test]
    async fn extra_env_is_injected_into_bash_execution() {
        let directory = tempfile::tempdir().unwrap();
        let mut extra = HashMap::new();
        extra.insert("CODEX_TEST_ENV_VAR".into(), "hello_env_policy".into());
        let tool = BashTool::with_sandbox_and_env(
            directory.path().into(),
            cnx_sandbox::sandbox::SandboxConfig {
                mode: cnx_sandbox::sandbox::SandboxMode::FullAccess,
                allow_network: true,
                ..Default::default()
            },
            extra,
        );
        let out = tool
            .execute(serde_json::json!({"command": "printf '%s' \"$CODEX_TEST_ENV_VAR\""}))
            .await
            .unwrap();
        assert_eq!(out, "hello_env_policy");
    }

    #[tokio::test]
    async fn env_policy_inherit_none_and_exclude_strip_parent_env() {
        let directory = tempfile::tempdir().unwrap();
        let tool = BashTool::with_sandbox_and_policy(
            directory.path().into(),
            cnx_sandbox::sandbox::SandboxConfig {
                mode: cnx_sandbox::sandbox::SandboxMode::FullAccess,
                allow_network: true,
                ..Default::default()
            },
            cnx_providers::codex_config::CodexShellEnvPolicy {
                inherit: Some("none".into()),
                set: HashMap::from([("CODEX_ONLY_SET".into(), "kept".into())]),
                include_only: Vec::new(),
                exclude: Vec::new(),
            },
        );
        let out = tool
            .execute(serde_json::json!({
                "command": "printf '%s|%s' \"${HOME:-}\" \"$CODEX_ONLY_SET\""
            }))
            .await
            .unwrap();
        assert_eq!(out, "|kept");

        let exclude_tool = BashTool::with_sandbox_and_policy(
            directory.path().into(),
            cnx_sandbox::sandbox::SandboxConfig {
                mode: cnx_sandbox::sandbox::SandboxMode::FullAccess,
                allow_network: true,
                ..Default::default()
            },
            cnx_providers::codex_config::CodexShellEnvPolicy {
                inherit: Some("all".into()),
                set: HashMap::new(),
                include_only: Vec::new(),
                exclude: vec!["HOME".into()],
            },
        );
        let out_excl = exclude_tool
            .execute(serde_json::json!({"command": "printf '%s' \"${HOME:-unset}\""}))
            .await
            .unwrap();
        assert_eq!(out_excl, "unset");
    }

    #[tokio::test]
    async fn cancelling_kills_descendants_before_their_next_write() {
        let directory = tempfile::tempdir().unwrap();
        let tool = BashTool::new(directory.path().into());
        let worker = tokio::spawn(async move {
            tool.execute(
                serde_json::json!({"command":"(touch ready; sleep 1; touch escaped) & wait"}),
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            while !directory.path().join("ready").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        worker.abort();
        assert!(worker.await.unwrap_err().is_cancelled());
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert!(!directory.path().join("escaped").exists());
    }

    #[tokio::test]
    async fn direct_program_and_args_execute_without_shell_interpretation() {
        let directory = tempfile::tempdir().unwrap();
        let tool = BashTool::with_sandbox(
            directory.path().into(),
            cnx_sandbox::sandbox::SandboxConfig {
                mode: cnx_sandbox::sandbox::SandboxMode::FullAccess,
                allow_network: false,
                ..Default::default()
            },
        );
        let out = tool
            .execute(serde_json::json!({
                "program": "printf",
                "args": ["%s|%s", "quote ' && ; $(uname)", "中文参数"]
            }))
            .await
            .unwrap();
        assert_eq!(out, "quote ' && ; $(uname)|中文参数");
    }

    #[tokio::test]
    async fn timeout_separates_retry_advice_into_structured_hint_line() {
        let directory = tempfile::tempdir().unwrap();
        let tool = BashTool::new(directory.path().into());
        let err = tool
            .execute(serde_json::json!({
                "command": "sleep 3",
                "timeout_secs": 1
            }))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.starts_with("Command timed out after 1 seconds\n[hint:"));
    }

    #[test]
    fn reads_referenced_python_script_and_classifies_missing_git_winerror2() {
        let directory = tempfile::tempdir().unwrap();
        let script_path = directory.path().join("status_check6.py");
        std::fs::write(
            &script_path,
            "import subprocess\nGIT = 'git'\nsubprocess.run([GIT, '-C', '.', 'log', '-1', 'FETCH_HEAD'])\n",
        )
        .unwrap();
        let parsed = cnx_sandbox::parse_shell_or_direct_arguments(&serde_json::json!({
            "program": "python",
            "args": ["status_check6.py"]
        }))
        .unwrap();
        let body = BashTool::read_referenced_script_body(directory.path(), &parsed)
            .expect("should load referenced workspace script");
        assert!(cnx_protocol::git_env::looks_like_missing_git_failure(
            &BashTool::summarize_parsed_command(&parsed),
            Some(&body),
            "FileNotFoundError: [WinError 2] The system cannot find the file specified.",
            false,
        ));
    }
}
