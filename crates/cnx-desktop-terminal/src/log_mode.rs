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

/// The system shell invocation for `command` on this platform.
pub fn shell_command(command: &str) -> Command {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(command);
        cmd
    }
    #[cfg(not(windows))]
    {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        let mut cmd = Command::new(shell);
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
    let output = wait_timeout(child, timeout);
    match output {
        Some(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).to_string();
            let stderr = String::from_utf8_lossy(&out.stderr);
            if !stderr.trim().is_empty() {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&stderr);
            }
            let is_error = !out.status.success();
            if is_error {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&format!("[exit code: {:?}]", out.status.code()));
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

fn wait_timeout(mut child: std::process::Child, timeout: Duration) -> Option<std::process::Output> {
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }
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

    #[cfg(not(windows))]
    #[test]
    fn log_mode_runs_command_and_captures_output() {
        let (output, is_error) = run_log_mode_command("echo anyong_log_mode_check", None);
        assert!(!is_error);
        assert!(output.contains("anyong_log_mode_check"));
    }

    #[cfg(not(windows))]
    #[test]
    fn log_mode_reports_failure_with_exit_code() {
        let (output, is_error) = run_log_mode_command("exit 3", None);
        assert!(is_error);
        assert!(output.contains("exit code: Some(3)"));
    }
}
