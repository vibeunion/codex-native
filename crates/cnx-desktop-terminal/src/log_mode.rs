//! Logs-mode command execution: runs a shell command typed into the terminal drawer's Logs
//! command box and renders its stdout/stderr next to the Agent bash tool results.

use std::process::Command;
use std::time::Duration;

/// Maximum number of locally executed Logs-mode entries kept in memory.
pub const MAX_LOG_MODE_ENTRIES: usize = 50;

/// One locally executed command and its captured output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogModeEntry {
    pub id: String,
    pub command: String,
    pub output: String,
    pub is_error: bool,
    pub running: bool,
}

impl LogModeEntry {
    pub fn running(id: impl Into<String>, command: impl Into<String>) -> Self {
        let command = command.into();
        Self {
            id: id.into(),
            output: format!("$ {command}"),
            command,
            is_error: false,
            running: true,
        }
    }

    /// Appends the command output (or failure reason) to the entry and clears the running flag.
    pub fn finish(&mut self, output: &str, is_error: bool) {
        if output.is_empty() {
            self.output = format!("$ {}", self.command);
        } else {
            self.output = format!("$ {}\n{}", self.command, output.trim_end());
        }
        self.is_error = is_error;
        self.running = false;
    }
}

/// Truncates an entry list to [`MAX_LOG_MODE_ENTRIES`], dropping the oldest entries first.
pub fn push_log_mode_entry(entries: &mut Vec<LogModeEntry>, entry: LogModeEntry) {
    entries.push(entry);
    if entries.len() > MAX_LOG_MODE_ENTRIES {
        let overflow = entries.len() - MAX_LOG_MODE_ENTRIES;
        entries.drain(0..overflow);
    }
}

/// Maximum number of bytes retained per stream (stdout/stderr) for a single Logs-mode command.
const MAX_LOG_MODE_STREAM_BYTES: usize = 512 * 1024;

/// The system shell invocation for `command` on this platform.
pub fn shell_command(command: &str) -> Command {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(command);
        cnx_protocol::process::hide_std_console_window(&mut cmd);
        cmd
    }
    #[cfg(not(windows))]
    {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        let mut cmd = Command::new(shell);
        cnx_protocol::process::hide_std_console_window(&mut cmd);
        cmd.arg("-c").arg(command);
        cmd
    }
}

/// Runs `command` with a timeout and returns `(combined output, is_error)`.
///
/// Never panics; spawn and timeout failures are reported as error output so the Logs drawer
/// always tells the user what happened instead of staying silent.
pub fn run_log_mode_command(command: &str, cwd: Option<&std::path::Path>) -> (String, bool) {
    let mut cmd = shell_command(command);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return (
                format!("Failed to start shell command: {err}\n无法启动 Shell 命令：{err}"),
                true,
            )
        }
    };
    let timeout = std::env::var("CNX_LOG_MODE_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_secs(60));
    match wait_timeout_bounded(child, timeout) {
        Some((status, stdout_bytes, stderr_bytes, truncated)) => {
            let mut text = decode_log_mode_bytes(&stdout_bytes);
            let stderr = decode_log_mode_bytes(&stderr_bytes);
            if !stderr.trim().is_empty() {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&stderr);
            }
            if truncated {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str("[output truncated at 512 KiB]");
            }
            let is_error = !status.success();
            if is_error {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&format!("[exit code: {:?}]", status.code()));
            }
            (text, is_error)
        }
        None => (
            format!(
                "Command timed out after {} ms.\n命令执行超时（{} ms）。",
                timeout.as_millis(),
                timeout.as_millis()
            ),
            true,
        ),
    }
}

fn decode_log_mode_bytes(bytes: &[u8]) -> String {
    cnx_runtime::decode_process_output(bytes)
}

fn spawn_bounded_reader<R: std::io::Read + Send + 'static>(
    mut reader: R,
    limit: usize,
) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut collected = Vec::new();
        let mut truncated = false;
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if collected.len() < limit {
                        let keep = (limit - collected.len()).min(n);
                        collected.extend_from_slice(&buf[..keep]);
                        if keep < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
                Err(_) => break,
            }
        }
        (collected, truncated)
    })
}

fn wait_timeout_bounded(
    mut child: std::process::Child,
    timeout: Duration,
) -> Option<(std::process::ExitStatus, Vec<u8>, Vec<u8>, bool)> {
    // Drain stdout and stderr concurrently so commands emitting more than the OS pipe buffer
    // never deadlock while waiting for exit.
    let stdout_handle = child
        .stdout
        .take()
        .map(|out| spawn_bounded_reader(out, MAX_LOG_MODE_STREAM_BYTES));
    let stderr_handle = child
        .stderr
        .take()
        .map(|err| spawn_bounded_reader(err, MAX_LOG_MODE_STREAM_BYTES));

    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stdout_handle {
                        let _ = h.join();
                    }
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return None;
            }
        }
    };

    let (stdout_bytes, out_trunc) = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let (stderr_bytes, err_trunc) = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    Some((status, stdout_bytes, stderr_bytes, out_trunc || err_trunc))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_mode_entry_formats_command_and_output() {
        let mut entry = LogModeEntry::running("id-1", "echo hi");
        assert!(entry.running);
        entry.finish("hi\n", false);
        assert_eq!(entry.output, "$ echo hi\nhi");
        assert!(!entry.is_error);
        assert!(!entry.running);
    }

    #[test]
    fn log_mode_entries_are_pruned_to_cap() {
        let mut entries = Vec::new();
        for idx in 0..(MAX_LOG_MODE_ENTRIES + 5) {
            push_log_mode_entry(
                &mut entries,
                LogModeEntry::running(format!("id-{idx}"), "true"),
            );
        }
        assert_eq!(entries.len(), MAX_LOG_MODE_ENTRIES);
        assert_eq!(entries.first().unwrap().id, "id-5");
        assert_eq!(
            entries.last().unwrap().id,
            format!("id-{}", MAX_LOG_MODE_ENTRIES + 4)
        );
    }

    #[test]
    fn log_mode_decodes_gbk_bytes_without_mojibake() {
        // CP936/GBK encoded sample matching Chinese Windows console output.
        let gbk: &[u8] = b"\xd6\xd0\xce\xc4\xca\xe4\xb3\xf6\xb2\xe2\xca\xd4";
        assert_eq!(decode_log_mode_bytes(gbk), "中文输出测试");
    }

    #[cfg(not(windows))]
    #[test]
    fn log_mode_runs_command_and_captures_output() {
        let (output, is_error) = run_log_mode_command("echo anyong_log_mode_check", None);
        assert!(!is_error);
        assert!(output.contains("anyong_log_mode_check"));
    }

    #[cfg(not(windows))]
    #[test]
    fn log_mode_handles_large_output_without_pipe_deadlock() {
        // Emit >128 KiB to exceed default OS pipe buffers and prove concurrent draining works.
        let (output, is_error) = run_log_mode_command(
            "awk 'BEGIN { for (i = 0; i < 4000; i++) print \"line_payload_0123456789_abcdefghij_\" i }'",
            None,
        );
        assert!(!is_error, "large output command failed: {output}");
        assert!(output.contains("line_payload_0123456789_abcdefghij_0"));
        assert!(output.contains("line_payload_0123456789_abcdefghij_3999"));
    }

    #[cfg(not(windows))]
    #[test]
    fn log_mode_reports_failure_with_exit_code() {
        let (output, is_error) = run_log_mode_command("exit 3", None);
        assert!(is_error);
        assert!(output.contains("exit code: Some(3)"));
    }
}
