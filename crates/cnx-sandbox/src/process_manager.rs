//! Persistent interactive PTY & background process session manager for agent tools.
//!
//! Supports `exec_command` (with optional pseudo-TTY via system `script` utility on Unix),
//! `write_stdin` for interactive REPLs / prompts / incremental output polling,
//! `stop_process` for tearing down background servers, and `list_processes` for desktop UI telemetry.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex as AsyncMutex, Notify};

use crate::sandbox::SandboxConfig;
use cnx_providers::codex_config::CodexShellEnvPolicy;

const MAX_OUTPUT_BUFFER_BYTES: usize = 256 * 1024;
const OUTPUT_BUFFER_TRIM_HIGH_WATER: usize =
    MAX_OUTPUT_BUFFER_BYTES + (MAX_OUTPUT_BUFFER_BYTES / 4);
const MAX_RETURNED_CHUNK_CHARS: usize = 24 * 1024;
const MAX_RETAINED_EXITED_SESSIONS: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessSnapshot {
    pub id: String,
    pub command: String,
    pub cwd: String,
    pub tty: bool,
    pub running: bool,
    pub exit_code: Option<i32>,
    pub started_at_ms: i64,
    pub recent_output: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecCommandOutput {
    pub session_id: String,
    pub running: bool,
    pub exit_code: Option<i32>,
    pub output: String,
}

struct ManagedProcess {
    id: String,
    command: String,
    cwd: PathBuf,
    tty: bool,
    started_at_ms: i64,
    stdin: AsyncMutex<Option<ChildStdin>>,
    child: AsyncMutex<Child>,
    pid: AtomicU32,
    output_buf: Arc<Mutex<Vec<u8>>>,
    read_cursor: Arc<Mutex<usize>>,
    output_notify: Arc<Notify>,
    output_bytes_written: Arc<AtomicUsize>,
    exit_code: Arc<Mutex<Option<i32>>>,
    stopped: Arc<Mutex<bool>>,
    _proxy_guard: Option<crate::network_guard::DomainFilterProxy>,
}

#[derive(Default)]
pub struct ProcessManager {
    sessions: Mutex<HashMap<String, Arc<ManagedProcess>>>,
    next_seq: Mutex<u64>,
}

impl std::fmt::Debug for ProcessManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessManager")
            .field("active_count", &self.list_processes().len())
            .finish()
    }
}

impl ProcessManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn allocate_id(&self) -> String {
        let seq = if let Ok(mut guard) = self.next_seq.lock() {
            *guard += 1;
            *guard
        } else {
            1
        };
        format!("proc-{seq}")
    }

    /// Starts a command in `cwd` (optionally with PTY via `script` on Unix) and waits up to
    /// `yield_time_ms` for output or exit before returning a live `session_id`.
    #[allow(clippy::too_many_arguments)]
    pub async fn exec_command(
        &self,
        cwd: &Path,
        command: &str,
        tty: bool,
        background: bool,
        yield_time_ms: Option<u64>,
        sandbox: Option<&SandboxConfig>,
        env_policy: Option<&CodexShellEnvPolicy>,
    ) -> Result<ExecCommandOutput> {
        self.exec_command_streaming(
            cwd,
            command,
            tty,
            background,
            yield_time_ms,
            sandbox,
            env_policy,
            None,
        )
        .await
    }

    /// Starts a command in `cwd`, streaming incremental UTF-8 output chunks to `stream_tx` as they arrive.
    #[allow(clippy::too_many_arguments)]
    pub async fn exec_command_streaming(
        &self,
        cwd: &Path,
        command: &str,
        tty: bool,
        background: bool,
        yield_time_ms: Option<u64>,
        sandbox: Option<&SandboxConfig>,
        env_policy: Option<&CodexShellEnvPolicy>,
        stream_tx: Option<tokio::sync::mpsc::Sender<String>>,
    ) -> Result<ExecCommandOutput> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            bail!("Command must not be empty");
        }
        self.exec_spec_streaming(
            cwd,
            &crate::brush_shell::ShellOrDirectCommand::Shell(trimmed.to_string()),
            tty,
            background,
            yield_time_ms,
            sandbox,
            env_policy,
            stream_tx,
        )
        .await
    }

    /// Starts either a Bash shell script or a Direct `argv` process in `cwd`, streaming incremental
    /// UTF-8 output chunks to `stream_tx` as they arrive.
    #[allow(clippy::too_many_arguments)]
    pub async fn exec_spec_streaming(
        &self,
        cwd: &Path,
        spec: &crate::brush_shell::ShellOrDirectCommand,
        tty: bool,
        background: bool,
        yield_time_ms: Option<u64>,
        sandbox: Option<&SandboxConfig>,
        env_policy: Option<&CodexShellEnvPolicy>,
        stream_tx: Option<tokio::sync::mpsc::Sender<String>>,
    ) -> Result<ExecCommandOutput> {
        let display_cmd = match spec {
            crate::brush_shell::ShellOrDirectCommand::Shell(s) => {
                let t = s.trim();
                if t.is_empty() {
                    bail!("Command must not be empty");
                }
                t.to_string()
            }
            crate::brush_shell::ShellOrDirectCommand::Direct(d) => {
                if d.program.trim().is_empty() {
                    bail!("Direct `program` must not be empty");
                }
                d.format_for_policy_and_display()
            }
        };
        let session_id = self.allocate_id();
        let wait_ms = yield_time_ms
            .unwrap_or(if background { 1_500 } else { 10_000 })
            .clamp(50, 30_000);

        let proxy_guard = if let Some(cfg) = sandbox {
            if cfg.allow_network
                && !cfg.allowed_domains.is_empty()
                && cfg.mode != crate::sandbox::SandboxMode::FullAccess
            {
                Some(
                    crate::network_guard::DomainFilterProxy::start(cfg.allowed_domains.clone())
                        .await?,
                )
            } else {
                None
            }
        } else {
            None
        };

        let mut cmd = build_process_command_from_spec(
            cwd,
            spec,
            tty,
            sandbox,
            env_policy,
            proxy_guard.as_ref().map(|p| p.port()),
        );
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
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd
            .spawn()
            .with_context(|| format!("Failed to spawn process for `{display_cmd}`"))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let output_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
        let read_cursor = Arc::new(Mutex::new(0usize));
        let output_bytes_written = Arc::new(AtomicUsize::new(0));
        let output_notify = Arc::new(Notify::new());
        if let Some(out) = stdout {
            spawn_reader_task(
                out,
                Arc::clone(&output_buf),
                Arc::clone(&read_cursor),
                Arc::clone(&output_bytes_written),
                Arc::clone(&output_notify),
            );
        }
        if let Some(err) = stderr {
            spawn_reader_task(
                err,
                Arc::clone(&output_buf),
                Arc::clone(&read_cursor),
                Arc::clone(&output_bytes_written),
                Arc::clone(&output_notify),
            );
        }

        let child_pid = child.id().unwrap_or(0);
        let proc = Arc::new(ManagedProcess {
            id: session_id.clone(),
            command: display_cmd,
            cwd: cwd.to_path_buf(),
            tty,
            started_at_ms: now_ms(),
            stdin: AsyncMutex::new(stdin),
            child: AsyncMutex::new(child),
            pid: AtomicU32::new(child_pid),
            output_buf,
            read_cursor,
            output_notify,
            output_bytes_written,
            exit_code: Arc::new(Mutex::new(None)),
            stopped: Arc::new(Mutex::new(false)),
            _proxy_guard: proxy_guard,
        });

        if let Ok(mut guard) = self.sessions.lock() {
            guard.insert(session_id.clone(), Arc::clone(&proc));
        }

        poll_for_output_or_exit_streaming(
            &proc,
            Duration::from_millis(wait_ms),
            tty || background,
            stream_tx.as_ref(),
        )
        .await;
        self.prune_stale_exited_sessions();
        Ok(snapshot_incremental(&proc))
    }

    /// Writes `chars` to a running process's stdin (if provided) and waits up to `yield_time_ms`
    /// for new incremental output.
    pub async fn write_stdin(
        &self,
        session_id: &str,
        chars: &str,
        yield_time_ms: Option<u64>,
    ) -> Result<ExecCommandOutput> {
        let proc = self
            .sessions
            .lock()
            .ok()
            .and_then(|g| g.get(session_id.trim()).cloned())
            .with_context(|| format!("Unknown process session_id: `{session_id}`"))?;

        if !chars.is_empty() {
            let mut stdin_guard = proc.stdin.lock().await;
            let Some(stdin) = stdin_guard.as_mut() else {
                bail!("Process `{session_id}` stdin is closed");
            };
            stdin
                .write_all(chars.as_bytes())
                .await
                .with_context(|| format!("Failed writing to stdin of `{session_id}`"))?;
            let _ = stdin.flush().await;
        }

        let wait_ms = yield_time_ms.unwrap_or(1_200).clamp(50, 15_000);
        poll_for_output_or_exit_streaming(&proc, Duration::from_millis(wait_ms), true, None).await;
        Ok(snapshot_incremental(&proc))
    }

    /// Terminates a managed process session and its child process group (on Unix).
    pub async fn stop_process(&self, session_id: &str) -> Result<String> {
        let proc = self
            .sessions
            .lock()
            .ok()
            .and_then(|g| g.get(session_id.trim()).cloned())
            .with_context(|| format!("Unknown process session_id: `{session_id}`"))?;

        if let Ok(mut flag) = proc.stopped.lock() {
            *flag = true;
        }
        {
            let mut stdin_guard = proc.stdin.lock().await;
            *stdin_guard = None;
        }
        let mut child = proc.child.lock().await;
        if let Ok(Some(status)) = child.try_wait() {
            proc.pid.store(0, Ordering::Release);
            let code = status.code().unwrap_or(-1);
            if let Ok(mut ec) = proc.exit_code.lock() {
                *ec = Some(code);
            }
            return Ok(format!(
                "Process `{session_id}` had already exited with code {code}."
            ));
        }
        #[cfg(unix)]
        if let Some(pid) = child.id().filter(|&p| p > 0 && p <= i32::MAX as u32) {
            terminate_unix_process_tree(pid, libc::SIGTERM);
        }
        let _ = child.kill().await;
        let _ = child.wait().await;
        proc.pid.store(0, Ordering::Release);
        if let Ok(mut ec) = proc.exit_code.lock() {
            if ec.is_none() {
                *ec = Some(-1);
            }
        }
        Ok(format!("Stopped process `{session_id}`."))
    }

    fn prune_stale_exited_sessions(&self) {
        let Ok(mut guard) = self.sessions.lock() else {
            return;
        };
        let mut exited: Vec<(String, i64)> = guard
            .iter()
            .filter_map(|(id, proc)| {
                let is_exited = proc.exit_code.lock().ok().and_then(|g| *g).is_some()
                    || proc.stopped.lock().map(|g| *g).unwrap_or(false);
                is_exited.then(|| (id.clone(), proc.started_at_ms))
            })
            .collect();
        if exited.len() <= MAX_RETAINED_EXITED_SESSIONS {
            return;
        }
        exited.sort_by_key(|(_, started_at_ms)| *started_at_ms);
        let remove_count = exited.len() - MAX_RETAINED_EXITED_SESSIONS;
        for (id, _) in exited.into_iter().take(remove_count) {
            guard.remove(&id);
        }
    }

    /// Lists all tracked agent processes (most recent first), pruning stale exited ones older than 20 entries.
    pub fn list_processes(&self) -> Vec<ProcessSnapshot> {
        let entries: Vec<Arc<ManagedProcess>> = self
            .sessions
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default();

        let mut snapshots = Vec::with_capacity(entries.len());
        for proc in entries {
            // Refresh exited status cleanly without blocking.
            if let Ok(mut child) = proc.child.try_lock() {
                if let Ok(Some(status)) = child.try_wait() {
                    proc.pid.store(0, Ordering::Release);
                    if let Ok(mut ec) = proc.exit_code.lock() {
                        *ec = Some(status.code().unwrap_or(-1));
                    }
                }
            }
            let exit_code = proc.exit_code.lock().ok().and_then(|g| *g);
            let stopped = proc.stopped.lock().map(|g| *g).unwrap_or(false);
            let running = exit_code.is_none() && !stopped;
            let recent_output = proc
                .output_buf
                .lock()
                .ok()
                .map(|buf| {
                    let s = crate::encoding::decode_process_output(&buf);
                    tail_chars(&s, 600)
                })
                .unwrap_or_default();
            snapshots.push(ProcessSnapshot {
                id: proc.id.clone(),
                command: proc.command.clone(),
                cwd: proc.cwd.display().to_string(),
                tty: proc.tty,
                running,
                exit_code,
                started_at_ms: proc.started_at_ms,
                recent_output,
            });
        }
        self.prune_stale_exited_sessions();
        snapshots.sort_by_key(|a| std::cmp::Reverse(a.started_at_ms));
        snapshots
    }

    /// Best-effort synchronous cleanup of any still-running background processes.
    pub fn stop_all(&self) {
        let entries: Vec<Arc<ManagedProcess>> = self
            .sessions
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default();
        for proc in entries {
            if let Ok(mut flag) = proc.stopped.lock() {
                *flag = true;
            }
            #[cfg_attr(not(unix), allow(unused_variables))]
            let pid = proc.pid.swap(0, Ordering::AcqRel);
            #[cfg(unix)]
            if pid > 0 && pid <= i32::MAX as u32 {
                terminate_unix_process_tree(pid, libc::SIGKILL);
            }
            if let Ok(mut child) = proc.child.try_lock() {
                let _ = child.start_kill();
            }
        }
    }
}

#[cfg(test)]
fn build_process_command(
    cwd: &Path,
    command_str: &str,
    tty: bool,
    sandbox: Option<&SandboxConfig>,
    env_policy: Option<&CodexShellEnvPolicy>,
    proxy_port: Option<u16>,
) -> Command {
    build_process_command_from_spec(
        cwd,
        &crate::brush_shell::ShellOrDirectCommand::Shell(command_str.to_string()),
        tty,
        sandbox,
        env_policy,
        proxy_port,
    )
}

fn build_process_command_from_spec(
    cwd: &Path,
    spec: &crate::brush_shell::ShellOrDirectCommand,
    tty: bool,
    sandbox: Option<&SandboxConfig>,
    env_policy: Option<&CodexShellEnvPolicy>,
    proxy_port: Option<u16>,
) -> Command {
    let mut cmd = match spec {
        crate::brush_shell::ShellOrDirectCommand::Direct(direct) if !tty => {
            let effective_cfg = sandbox.cloned().unwrap_or(SandboxConfig {
                mode: crate::sandbox::SandboxMode::FullAccess,
                allow_network: true,
                ..Default::default()
            });
            crate::sandbox::build_sandboxed_direct_command_with_proxy(
                cwd,
                direct,
                effective_cfg,
                proxy_port,
            )
        }
        _ => {
            let shell_body: std::borrow::Cow<'_, str> = match spec {
                crate::brush_shell::ShellOrDirectCommand::Shell(s) => {
                    std::borrow::Cow::Borrowed(s.trim())
                }
                crate::brush_shell::ShellOrDirectCommand::Direct(d) => {
                    let mut quoted = Vec::with_capacity(1 + d.args.len());
                    quoted.push(crate::ssh_bridge::shell_single_quote(&d.program));
                    for a in &d.args {
                        quoted.push(crate::ssh_bridge::shell_single_quote(a));
                    }
                    std::borrow::Cow::Owned(quoted.join(" "))
                }
            };
            let command_str = shell_body.as_ref();
            if let Some(cfg) = sandbox.filter(|cfg| {
                !tty || cfg.mode != crate::sandbox::SandboxMode::FullAccess || !cfg.allow_network
            }) {
                let effective_cmd = if tty {
                    #[cfg(target_os = "macos")]
                    {
                        std::borrow::Cow::Owned(format!(
                            "script -q /dev/null sh -c {}",
                            crate::ssh_bridge::shell_single_quote(command_str)
                        ))
                    }
                    #[cfg(all(unix, not(target_os = "macos")))]
                    {
                        std::borrow::Cow::Owned(format!(
                            "script -q -e -c {} /dev/null",
                            crate::ssh_bridge::shell_single_quote(command_str)
                        ))
                    }
                    #[cfg(not(unix))]
                    {
                        let _ = tty;
                        std::borrow::Cow::Borrowed(command_str)
                    }
                } else {
                    std::borrow::Cow::Borrowed(command_str)
                };
                crate::sandbox::build_sandboxed_shell_command_with_proxy(
                    cwd,
                    &effective_cmd,
                    cfg.clone(),
                    proxy_port,
                )
            } else if tty {
                #[cfg(target_os = "macos")]
                {
                    let mut c = Command::new("script");
                    c.arg("-q")
                        .arg("/dev/null")
                        .arg("sh")
                        .arg("-c")
                        .arg(command_str);
                    c.current_dir(cwd);
                    c
                }
                #[cfg(all(unix, not(target_os = "macos")))]
                {
                    let mut c = Command::new("script");
                    c.arg("-q")
                        .arg("-e")
                        .arg("-c")
                        .arg(command_str)
                        .arg("/dev/null");
                    c.current_dir(cwd);
                    c
                }
                #[cfg(not(unix))]
                {
                    let _ = tty;
                    let cfg = SandboxConfig {
                        mode: crate::sandbox::SandboxMode::FullAccess,
                        allow_network: true,
                        ..Default::default()
                    };
                    crate::sandbox::build_sandboxed_shell_command_with_proxy(
                        cwd,
                        command_str,
                        cfg,
                        proxy_port,
                    )
                }
            } else {
                let _ = proxy_port;
                #[cfg(unix)]
                {
                    let mut c = Command::new("sh");
                    c.arg("-c").arg(command_str).current_dir(cwd);
                    c
                }
                #[cfg(target_os = "windows")]
                {
                    crate::windows_sandbox::build_windows_brush_shell_command(cwd, command_str)
                }
                #[cfg(not(any(unix, target_os = "windows")))]
                {
                    let mut c = Command::new("sh");
                    c.arg("-c").arg(command_str).current_dir(cwd);
                    c
                }
            }
        }
    };

    if let Some(policy) = env_policy {
        crate::sandbox::apply_env_policy_preserving_sandbox(&mut cmd, policy);
    }
    if tty {
        cmd.env("TERM", "xterm-256color");
    }
    cmd
}

fn spawn_reader_task<R>(
    mut reader: R,
    buf: Arc<Mutex<Vec<u8>>>,
    read_cursor: Arc<Mutex<usize>>,
    bytes_written: Arc<AtomicUsize>,
    notify: Arc<Notify>,
) where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk).await {
                Ok(0) | Err(_) => {
                    notify.notify_waiters();
                    break;
                }
                Ok(n) => {
                    if let Ok(mut guard) = buf.lock() {
                        guard.extend_from_slice(&chunk[..n]);
                        if guard.len() > OUTPUT_BUFFER_TRIM_HIGH_WATER {
                            let excess = guard.len() - MAX_OUTPUT_BUFFER_BYTES;
                            guard.drain(..excess);
                            if let Ok(mut cursor) = read_cursor.lock() {
                                *cursor = cursor.saturating_sub(excess);
                            }
                        }
                        bytes_written.fetch_add(n, Ordering::Release);
                    }
                    notify.notify_waiters();
                }
            }
        }
    });
}

fn flush_stream_delta(
    proc: &Arc<ManagedProcess>,
    streamed_written: &mut usize,
    stream_tx: Option<&tokio::sync::mpsc::Sender<String>>,
) {
    let Some(tx) = stream_tx else {
        return;
    };
    if let Ok(buf) = proc.output_buf.lock() {
        let total_written = proc.output_bytes_written.load(Ordering::Acquire);
        let base = total_written.saturating_sub(buf.len());
        let start = (*streamed_written).saturating_sub(base).min(buf.len());
        if buf.len() > start {
            let text = crate::encoding::decode_process_output(&buf[start..]);
            *streamed_written = base + buf.len();
            if !text.is_empty() {
                let _ = tx.try_send(text);
            }
        }
    }
}

async fn poll_for_output_or_exit_streaming(
    proc: &Arc<ManagedProcess>,
    max_wait: Duration,
    return_on_idle_output: bool,
    stream_tx: Option<&tokio::sync::mpsc::Sender<String>>,
) {
    let deadline = Instant::now() + max_wait;
    let initial_written = proc.output_bytes_written.load(Ordering::Acquire);
    let mut last_written = initial_written;
    let mut streamed_written = initial_written;
    let mut last_growth = Instant::now();

    loop {
        let notified = proc.output_notify.notified();
        let is_stopped = proc.stopped.lock().map(|g| *g).unwrap_or(false);
        {
            let mut child = proc.child.lock().await;
            if is_stopped {
                let _ = child.start_kill();
                proc.pid.store(0, Ordering::Release);
                break;
            }
            if let Ok(Some(status)) = child.try_wait() {
                proc.pid.store(0, Ordering::Release);
                if let Ok(mut ec) = proc.exit_code.lock() {
                    *ec = Some(status.code().unwrap_or(-1));
                }
                // Allow a brief flush window for reader tasks.
                tokio::time::sleep(Duration::from_millis(30)).await;
                flush_stream_delta(proc, &mut streamed_written, stream_tx);
                break;
            }
        }
        flush_stream_delta(proc, &mut streamed_written, stream_tx);
        let now_written = proc.output_bytes_written.load(Ordering::Acquire);
        if now_written != last_written {
            last_written = now_written;
            last_growth = Instant::now();
        } else if return_on_idle_output
            && now_written > initial_written
            && last_growth.elapsed() >= Duration::from_millis(220)
        {
            // Output stabilized after emitting new data (interactive TTY or background daemon).
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let until_deadline = deadline.saturating_duration_since(now);
        let step = if return_on_idle_output && now_written > initial_written {
            Duration::from_millis(220)
                .saturating_sub(last_growth.elapsed())
                .min(Duration::from_millis(80))
        } else {
            Duration::from_millis(80)
        }
        .min(until_deadline)
        .max(Duration::from_millis(1));
        tokio::select! {
            _ = notified => {}
            _ = tokio::time::sleep(step) => {}
        }
    }
}

fn snapshot_incremental(proc: &Arc<ManagedProcess>) -> ExecCommandOutput {
    let exit_code = proc.exit_code.lock().ok().and_then(|g| *g);
    let stopped = proc.stopped.lock().map(|g| *g).unwrap_or(false);
    let running = exit_code.is_none() && !stopped;
    let output = match (proc.output_buf.lock(), proc.read_cursor.lock()) {
        (Ok(buf), Ok(mut cursor)) => {
            if *cursor > buf.len() {
                *cursor = 0;
            }
            let slice = &buf[*cursor..];
            let text = crate::encoding::decode_process_output(slice);
            *cursor = buf.len();
            tail_chars(&text, MAX_RETURNED_CHUNK_CHARS)
        }
        _ => String::new(),
    };
    ExecCommandOutput {
        session_id: proc.id.clone(),
        running,
        exit_code,
        output,
    }
}

fn tail_chars(text: &str, max_chars: usize) -> String {
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_string();
    }
    let skip = total - max_chars;
    let tail: String = text.chars().skip(skip).collect();
    format!("...[truncated]...\n{tail}")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// Extracts the numeric parent PID (`ppid`) from Linux `/proc/<pid>/stat` content,
/// safely handling `comm` fields containing spaces or nested parentheses.
pub fn parse_ppid_from_proc_stat(stat_content: &str) -> Option<u32> {
    let close_paren = stat_content.rfind(')')?;
    let rest = stat_content.get(close_paren + 1..)?.trim_start();
    let mut fields = rest.split_whitespace();
    let _state = fields.next()?;
    fields.next()?.parse::<u32>().ok()
}

#[cfg(unix)]
fn collect_unix_descendant_pids(root_pid: u32) -> Vec<u32> {
    use std::collections::{HashMap, HashSet, VecDeque};
    let mut children_map: HashMap<u32, Vec<u32>> = HashMap::new();

    #[cfg(target_os = "linux")]
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            if let Ok(stat_raw) = std::fs::read_to_string(entry.path().join("stat")) {
                if let Some(ppid) = parse_ppid_from_proc_stat(&stat_raw) {
                    children_map.entry(ppid).or_default().push(pid);
                }
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    if let Ok(out) = std::process::Command::new("ps")
        .args(["-axo", "pid=,ppid="])
        .output()
    {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let mut parts = line.split_whitespace();
                if let (Some(Ok(pid)), Some(Ok(ppid))) = (
                    parts.next().map(str::parse::<u32>),
                    parts.next().map(str::parse::<u32>),
                ) {
                    children_map.entry(ppid).or_default().push(pid);
                }
            }
        }
    }

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    let mut descendants = Vec::new();
    visited.insert(root_pid);
    queue.push_back(root_pid);
    while let Some(cur) = queue.pop_front() {
        if let Some(kids) = children_map.get(&cur) {
            for &kid in kids {
                if kid > 1 && visited.insert(kid) {
                    descendants.push(kid);
                    queue.push_back(kid);
                }
            }
        }
    }
    descendants
}

#[cfg(unix)]
fn terminate_unix_process_tree(root_pid: u32, sig: i32) {
    let descendants = collect_unix_descendant_pids(root_pid);
    unsafe {
        let _ = libc::kill(-(root_pid as i32), sig);
        for &desc_pid in descendants.iter().rev() {
            if desc_pid <= i32::MAX as u32 {
                let _ = libc::kill(desc_pid as i32, sig);
            }
        }
        let _ = libc::kill(root_pid as i32, sig);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn spawn_reader_task_high_water_trims_and_updates_cursor() {
        let (mut writer, reader) = tokio::io::duplex(64 * 1024);
        let buf = Arc::new(Mutex::new(Vec::new()));
        let cursor = Arc::new(Mutex::new(MAX_OUTPUT_BUFFER_BYTES));
        let written = Arc::new(AtomicUsize::new(0));
        let notify = Arc::new(Notify::new());

        spawn_reader_task(
            reader,
            Arc::clone(&buf),
            Arc::clone(&cursor),
            Arc::clone(&written),
            Arc::clone(&notify),
        );

        let total = OUTPUT_BUFFER_TRIM_HIGH_WATER + 8192;
        let payload = vec![b'x'; total];
        writer.write_all(&payload).await.expect("write");
        drop(writer);

        let deadline = Instant::now() + Duration::from_secs(3);
        while written.load(Ordering::Acquire) < total && Instant::now() < deadline {
            tokio::select! {
                _ = notify.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }

        assert_eq!(written.load(Ordering::Acquire), total);
        let guard = buf.lock().unwrap();
        assert!(guard.len() <= OUTPUT_BUFFER_TRIM_HIGH_WATER);
        assert!(guard.len() >= MAX_OUTPUT_BUFFER_BYTES);
        let c = *cursor.lock().unwrap();
        assert!(c <= guard.len());
    }

    #[tokio::test]
    async fn exec_command_streaming_delivers_output_via_notify() {
        let pm = ProcessManager::new();
        let (tx, mut rx) = tokio::sync::mpsc::channel(32);
        let cwd = std::env::temp_dir();
        let cmd = if cfg!(windows) {
            "echo hello_notify_stream"
        } else {
            "printf 'hello_notify_stream\\n'"
        };
        let wait_ms = if cfg!(windows) { 10_000 } else { 2_000 };
        let out = pm
            .exec_command_streaming(&cwd, cmd, false, false, Some(wait_ms), None, None, Some(tx))
            .await
            .expect("exec_command_streaming");

        let mut streamed = String::new();
        while let Ok(chunk) = rx.try_recv() {
            streamed.push_str(&chunk);
        }
        assert!(!out.running);
        assert_eq!(out.exit_code, Some(0));
        assert!(
            streamed.contains("hello_notify_stream") || out.output.contains("hello_notify_stream"),
            "streamed={streamed:?}, output={:?}",
            out.output
        );
    }

    #[test]
    fn tty_does_not_bypass_restricted_sandbox() {
        let cwd = std::env::temp_dir();
        let ro_cfg = SandboxConfig {
            mode: crate::sandbox::SandboxMode::ReadOnly,
            allow_network: false,
            ..Default::default()
        };
        let cmd = build_process_command(&cwd, "echo hi", true, Some(&ro_cfg), None, None);
        let prog = cmd.as_std().get_program().to_string_lossy();
        assert_ne!(
            prog.as_ref(),
            "script",
            "tty: true must not spawn unsandboxed 'script' directly under restricted sandbox"
        );
    }

    #[test]
    fn env_policy_preserves_sandbox_tmpdir_and_metadata() {
        let mut synthetic = Command::new("sh");
        synthetic
            .env("TMPDIR", "/tmp")
            .env("CODEX_SANDBOX_MODE", "workspace-write");
        let policy = CodexShellEnvPolicy {
            inherit: Some("none".into()),
            ..Default::default()
        };
        crate::sandbox::apply_env_policy_preserving_sandbox(&mut synthetic, &policy);
        let envs: HashMap<std::ffi::OsString, Option<std::ffi::OsString>> = synthetic
            .as_std()
            .get_envs()
            .map(|(k, v)| (k.to_os_string(), v.map(|s| s.to_os_string())))
            .collect();
        assert_eq!(
            envs.get(std::ffi::OsStr::new("CODEX_SANDBOX_MODE"))
                .and_then(|v| v.as_ref()),
            Some(&std::ffi::OsString::from("workspace-write"))
        );
        assert_eq!(
            envs.get(std::ffi::OsStr::new("TMPDIR"))
                .and_then(|v| v.as_ref()),
            Some(&std::ffi::OsString::from("/tmp"))
        );

        #[cfg(target_os = "macos")]
        if Path::new("/usr/bin/sandbox-exec").exists() {
            let cwd = std::env::temp_dir();
            let ws_cfg = SandboxConfig {
                mode: crate::sandbox::SandboxMode::WorkspaceWrite,
                allow_network: false,
                ..Default::default()
            };
            let cmd =
                build_process_command(&cwd, "echo hi", false, Some(&ws_cfg), Some(&policy), None);
            let cmd_envs: HashMap<std::ffi::OsString, Option<std::ffi::OsString>> = cmd
                .as_std()
                .get_envs()
                .map(|(k, v)| (k.to_os_string(), v.map(|s| s.to_os_string())))
                .collect();
            assert_eq!(
                cmd_envs
                    .get(std::ffi::OsStr::new("TMPDIR"))
                    .and_then(|v| v.as_ref()),
                Some(&std::ffi::OsString::from("/tmp"))
            );
        }
    }

    #[tokio::test]
    async fn exited_sessions_are_pruned_above_cap() {
        let pm = ProcessManager::new();
        let cwd = std::env::temp_dir();
        // Use Direct cmd.exe on Windows so 25 sequential spawns exercise session
        // pruning without re-launching the full embedded Brush binary 25 times.
        let spec = if cfg!(windows) {
            crate::brush_shell::ShellOrDirectCommand::Direct(
                crate::brush_shell::DirectCommandSpec::new(
                    "cmd.exe",
                    vec!["/d".into(), "/c".into(), "exit".into(), "0".into()],
                )
                .unwrap(),
            )
        } else {
            crate::brush_shell::ShellOrDirectCommand::Shell("true".into())
        };
        let yield_time_ms = if cfg!(windows) { 10_000 } else { 1_000 };
        for _ in 0..25 {
            let out = pm
                .exec_spec_streaming(
                    &cwd,
                    &spec,
                    false,
                    false,
                    Some(yield_time_ms),
                    None,
                    None,
                    None,
                )
                .await
                .expect("exec");
            assert!(!out.running);
        }
        let retained = pm.sessions.lock().unwrap().len();
        assert!(
            retained <= MAX_RETAINED_EXITED_SESSIONS,
            "retained={retained}"
        );
    }

    #[tokio::test]
    async fn exec_spec_streaming_supports_direct_argv_without_shell() {
        let pm = ProcessManager::new();
        let cwd = std::env::temp_dir();
        let spec = if cfg!(windows) {
            crate::brush_shell::ShellOrDirectCommand::Direct(
                crate::brush_shell::DirectCommandSpec::new(
                    "cmd.exe",
                    vec![
                        "/d".into(),
                        "/c".into(),
                        "echo".into(),
                        "direct_pm_ok".into(),
                    ],
                )
                .unwrap(),
            )
        } else {
            crate::brush_shell::ShellOrDirectCommand::Direct(
                crate::brush_shell::DirectCommandSpec::new(
                    "printf",
                    vec!["%s\n".into(), "direct_pm_ok".into()],
                )
                .unwrap(),
            )
        };
        let wait_ms = if cfg!(windows) { 10_000 } else { 2_000 };
        let out = pm
            .exec_spec_streaming(&cwd, &spec, false, false, Some(wait_ms), None, None, None)
            .await
            .expect("exec_spec_streaming");
        assert!(!out.running);
        assert_eq!(out.exit_code, Some(0));
        assert!(
            out.output.contains("direct_pm_ok"),
            "output={:?}",
            out.output
        );
    }
    #[test]
    fn parse_ppid_from_proc_stat_handles_parens_and_spaces_in_comm() {
        assert_eq!(
            parse_ppid_from_proc_stat("4123 (node (worker 2)) S 3980 3980 3980 0 -1 4194304"),
            Some(3980)
        );
        assert_eq!(parse_ppid_from_proc_stat("99 (sh) R 1 99 99 0 -1"), Some(1));
        assert_eq!(parse_ppid_from_proc_stat("malformed"), None);
    }

    #[tokio::test]
    async fn foreground_non_tty_command_waits_across_idle_output_gap() {
        let pm = ProcessManager::new();
        let cwd = std::env::temp_dir();
        let spec = if cfg!(windows) {
            crate::brush_shell::ShellOrDirectCommand::Direct(
                crate::brush_shell::DirectCommandSpec::new(
                    "cmd.exe",
                    vec![
                        "/d".into(),
                        "/c".into(),
                        "echo part_one & ping -n 2 127.0.0.1 >NUL & echo part_two".into(),
                    ],
                )
                .unwrap(),
            )
        } else {
            crate::brush_shell::ShellOrDirectCommand::Shell(
                "printf 'part_one\n'; sleep 0.35; printf 'part_two\n'".into(),
            )
        };
        let out = pm
            .exec_spec_streaming(&cwd, &spec, false, false, Some(10_000), None, None, None)
            .await
            .expect("exec_spec_streaming");
        assert!(
            !out.running,
            "foreground non-TTY command must wait for exit"
        );
        assert_eq!(out.exit_code, Some(0));
        assert!(out.output.contains("part_one"), "output={:?}", out.output);
        assert!(out.output.contains("part_two"), "output={:?}", out.output);
    }

    #[tokio::test]
    async fn background_command_returns_promptly_after_initial_output_stabilizes() {
        let pm = ProcessManager::new();
        let cwd = std::env::temp_dir();
        let spec = if cfg!(windows) {
            crate::brush_shell::ShellOrDirectCommand::Direct(
                crate::brush_shell::DirectCommandSpec::new(
                    "cmd.exe",
                    vec![
                        "/d".into(),
                        "/c".into(),
                        "echo bg_ready & ping -n 6 127.0.0.1 >NUL".into(),
                    ],
                )
                .unwrap(),
            )
        } else {
            crate::brush_shell::ShellOrDirectCommand::Shell("printf 'bg_ready\n'; sleep 5".into())
        };
        let started = Instant::now();
        let out = pm
            .exec_spec_streaming(&cwd, &spec, false, true, Some(4_500), None, None, None)
            .await
            .expect("exec_spec_streaming");
        assert!(out.running, "background daemon should remain running");
        assert!(out.output.contains("bg_ready"), "output={:?}", out.output);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "background command should return once initial output stabilizes, elapsed={:?}",
            started.elapsed()
        );
        let _ = pm.stop_process(&out.session_id).await;
    }
}
