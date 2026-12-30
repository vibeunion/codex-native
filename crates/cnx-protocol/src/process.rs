//! Cross-platform background child-process helpers and `SafeSubprocess` crash diagnostics.
//!
//! On Windows, `codex-native.exe` runs under `windows_subsystem = "windows"`
//! without an attached console. Any console child (`cmd.exe`, `powershell.exe`,
//! `git.exe`, `gh.exe`, `python.exe`, `whisper-cli.exe`, MCP stdio servers, etc.)
//! spawned without `CREATE_NO_WINDOW` (`0x0800_0000`) causes Windows / Windows
//! Terminal to pop open a visible black console window that can also block on
//! `CONIN$` or Console QuickEdit mode.

use std::path::{Path, PathBuf};

/// Win32 `CREATE_NO_WINDOW` process creation flag (`0x0800_0000`).
pub const WINDOWS_CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Well-known Windows `NTSTATUS` process termination codes surfaced via `ExitStatus::code()`.
pub const NTSTATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
pub const NTSTATUS_INVALID_IMAGE_FORMAT: u32 = 0xC000_007B;
pub const NTSTATUS_DLL_NOT_FOUND: u32 = 0xC000_0135;
pub const NTSTATUS_DLL_INIT_FAILED: u32 = 0xC000_0142;
pub const NTSTATUS_STACK_BUFFER_OVERRUN: u32 = 0xC000_0409;

/// Structured failure classification for external native companion processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubprocessCrashKind {
    /// Windows `0xC0000135` (`STATUS_DLL_NOT_FOUND`): missing sibling `.dll` or VC++ runtime.
    MissingDll,
    /// Windows `0xC000007B` (`STATUS_INVALID_IMAGE_FORMAT`): x86/x64/ARM64 binary/DLL mismatch.
    ArchMismatch,
    /// Windows `0xC0000409` (`STATUS_STACK_BUFFER_OVERRUN` / `__fastfail` / CRT `abort()`).
    FastFailStackAbort,
    /// Windows `0xC0000005` (`STATUS_ACCESS_VIOLATION`).
    AccessViolation,
    /// Windows `0xC0000142` (`STATUS_DLL_INIT_FAILED`).
    DllInitFailed,
    /// Standard non-zero exit status.
    NonZeroExit(i32),
    /// Terminated by signal on Unix (`ExitStatus::code() == None`).
    TerminatedBySignal,
}

/// Classify a process `ExitStatus::code()` into `None` (clean exit `0`) or a structured crash kind.
pub fn classify_subprocess_exit_code(code: Option<i32>) -> Option<SubprocessCrashKind> {
    match code {
        Some(0) => None,
        Some(raw) => match raw as u32 {
            NTSTATUS_DLL_NOT_FOUND => Some(SubprocessCrashKind::MissingDll),
            NTSTATUS_INVALID_IMAGE_FORMAT => Some(SubprocessCrashKind::ArchMismatch),
            NTSTATUS_STACK_BUFFER_OVERRUN => Some(SubprocessCrashKind::FastFailStackAbort),
            NTSTATUS_ACCESS_VIOLATION => Some(SubprocessCrashKind::AccessViolation),
            NTSTATUS_DLL_INIT_FAILED => Some(SubprocessCrashKind::DllInitFailed),
            _ => Some(SubprocessCrashKind::NonZeroExit(raw)),
        },
        None => Some(SubprocessCrashKind::TerminatedBySignal),
    }
}

/// Formats an actionable bilingual diagnostic string for a failed companion subprocess exit.
pub fn format_subprocess_exit_diagnostic(
    binary_name: &str,
    code: Option<i32>,
    stderr: &str,
    chinese: bool,
) -> String {
    let trimmed_err = stderr.trim();
    let suffix = if trimmed_err.is_empty() {
        String::new()
    } else if chinese {
        format!("（输出：{trimmed_err}）")
    } else {
        format!(" (stderr: {trimmed_err})")
    };
    match classify_subprocess_exit_code(code) {
        None => String::new(),
        Some(SubprocessCrashKind::MissingDll) => {
            if chinese {
                format!(
                    "{binary_name} 启动失败（0xC0000135 缺少运行库 DLL）：请确认同目录运行库 DLL 完整，并已安装 Microsoft Visual C++ 2015-2022 Redistributable{suffix}"
                )
            } else {
                format!(
                    "{binary_name} failed to start (0xC0000135 missing runtime DLL): ensure companion DLLs exist next to the binary and Microsoft Visual C++ Redistributable is installed{suffix}"
                )
            }
        }
        Some(SubprocessCrashKind::ArchMismatch) => {
            if chinese {
                format!(
                    "{binary_name} 架构不匹配（0xC000007B 无效映像格式）：二进制与当前系统 CPU 架构或同目录 DLL 位数不一致{suffix}"
                )
            } else {
                format!(
                    "{binary_name} failed to start (0xC000007B architecture mismatch between binary and sibling DLLs){suffix}"
                )
            }
        }
        Some(SubprocessCrashKind::FastFailStackAbort) => {
            if chinese {
                format!(
                    "{binary_name} 发生原生运行库安全中止（0xC0000409）：请检查输入文件或模型文件是否损坏，或重新安装内置组件{suffix}"
                )
            } else {
                format!(
                    "{binary_name} aborted with native runtime fast-fail (0xC0000409): verify input/model integrity or reinstall the bundled binary{suffix}"
                )
            }
        }
        Some(SubprocessCrashKind::AccessViolation) => {
            if chinese {
                format!(
                    "{binary_name} 发生内存访问异常（0xC0000005）：模型文件可能不完整或版本不兼容{suffix}"
                )
            } else {
                format!(
                    "{binary_name} crashed with access violation (0xC0000005): model file may be truncated or incompatible{suffix}"
                )
            }
        }
        Some(SubprocessCrashKind::DllInitFailed) => {
            if chinese {
                format!(
                    "{binary_name} 动态库初始化失败（0xC0000142）：系统权限策略或安全软件拦截了运行库加载{suffix}"
                )
            } else {
                format!("{binary_name} failed during DLL initialization (0xC0000142){suffix}")
            }
        }
        Some(SubprocessCrashKind::TerminatedBySignal) => {
            if chinese {
                format!("{binary_name} 被系统信号终止{suffix}")
            } else {
                format!("{binary_name} was terminated by signal{suffix}")
            }
        }
        Some(SubprocessCrashKind::NonZeroExit(exit_code)) => {
            if !trimmed_err.is_empty() {
                if chinese {
                    format!("{binary_name} 执行失败（退出码 {exit_code}）：{trimmed_err}")
                } else {
                    format!("{binary_name} failed (exit code {exit_code}): {trimmed_err}")
                }
            } else if chinese {
                format!("{binary_name} 执行失败（退出码 {exit_code}）")
            } else {
                format!("{binary_name} failed (exit code {exit_code})")
            }
        }
    }
}

/// Suppress visible console window allocation on Windows for background
/// `std::process::Command` invocations (no-op on Unix).
#[inline]
pub fn hide_std_console_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(WINDOWS_CREATE_NO_WINDOW);
    }
    cmd
}

/// Suppress visible console window allocation on Windows for background
/// `tokio::process::Command` invocations (no-op on Unix).
#[inline]
pub fn hide_tokio_console_window(
    cmd: &mut tokio::process::Command,
) -> &mut tokio::process::Command {
    hide_std_console_window(cmd.as_std_mut());
    cmd
}

/// Prepares an external companion binary (`whisper-cli`, `coreutils`, etc.) so
/// Windows console windows stay hidden and sibling `.dll` libraries next to the
/// executable always resolve first regardless of the user's ambient `PATH`.
pub fn configure_isolated_companion_command<'a>(
    cmd: &'a mut std::process::Command,
    binary_path: &Path,
) -> &'a mut std::process::Command {
    hide_std_console_window(cmd);
    if let Some(parent) = binary_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty() && dir.is_dir())
    {
        let resolved_parent = parent
            .canonicalize()
            .unwrap_or_else(|_| parent.to_path_buf());
        cmd.current_dir(&resolved_parent);
        let mut search_dirs: Vec<PathBuf> = vec![resolved_parent.clone()];
        if let Some(existing_path) = std::env::var_os("PATH") {
            for entry in std::env::split_paths(&existing_path) {
                if entry != resolved_parent && entry != parent {
                    search_dirs.push(entry);
                }
            }
        }
        if let Ok(joined) = std::env::join_paths(search_dirs) {
            cmd.env("PATH", joined);
        }
    }
    cmd
}

/// Kill an entire process tree (`PID` and all descendant processes) on Windows
/// without flashing a console window (no-op on Unix, which uses `kill(-pgid)`).
pub fn kill_windows_process_tree(pid: u32) {
    #[cfg(windows)]
    if pid > 0 {
        let mut kill = std::process::Command::new("taskkill");
        kill.args(["/F", "/T", "/PID", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        hide_std_console_window(&mut kill);
        let _ = kill.status();
    }
    #[cfg(not(windows))]
    let _ = pid;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_windows_ntstatus_and_unix_exit_codes_deterministically() {
        assert_eq!(classify_subprocess_exit_code(Some(0)), None);
        assert_eq!(
            classify_subprocess_exit_code(Some(NTSTATUS_DLL_NOT_FOUND as i32)),
            Some(SubprocessCrashKind::MissingDll)
        );
        assert_eq!(
            classify_subprocess_exit_code(Some(NTSTATUS_INVALID_IMAGE_FORMAT as i32)),
            Some(SubprocessCrashKind::ArchMismatch)
        );
        assert_eq!(
            classify_subprocess_exit_code(Some(NTSTATUS_STACK_BUFFER_OVERRUN as i32)),
            Some(SubprocessCrashKind::FastFailStackAbort)
        );
        assert_eq!(
            classify_subprocess_exit_code(Some(NTSTATUS_ACCESS_VIOLATION as i32)),
            Some(SubprocessCrashKind::AccessViolation)
        );
        assert_eq!(
            classify_subprocess_exit_code(Some(NTSTATUS_DLL_INIT_FAILED as i32)),
            Some(SubprocessCrashKind::DllInitFailed)
        );
        assert_eq!(
            classify_subprocess_exit_code(Some(2)),
            Some(SubprocessCrashKind::NonZeroExit(2))
        );
        assert_eq!(
            classify_subprocess_exit_code(None),
            Some(SubprocessCrashKind::TerminatedBySignal)
        );

        let zh = format_subprocess_exit_diagnostic(
            "whisper-cli",
            Some(NTSTATUS_DLL_NOT_FOUND as i32),
            "",
            true,
        );
        assert!(zh.contains("0xC0000135") && zh.contains("Visual C++"));
        let fastfail = format_subprocess_exit_diagnostic(
            "whisper-cli",
            Some(NTSTATUS_STACK_BUFFER_OVERRUN as i32),
            "abort",
            true,
        );
        assert!(fastfail.contains("0xC0000409") && fastfail.contains("abort"));
    }

    #[test]
    fn isolated_companion_command_prepends_binary_parent_to_path() {
        let dir = std::env::temp_dir().join(format!(
            "cnx-proc-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let bin_dir = dir.join("whisper");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let fake_bin = bin_dir.join("whisper-cli");
        std::fs::write(&fake_bin, b"stub").unwrap();

        let mut cmd = std::process::Command::new(&fake_bin);
        configure_isolated_companion_command(&mut cmd, &fake_bin);
        assert_eq!(
            cmd.get_current_dir(),
            Some(bin_dir.canonicalize().unwrap().as_path())
        );
        let configured_path = cmd
            .get_envs()
            .find(|(k, _)| *k == "PATH")
            .and_then(|(_, v)| v)
            .expect("PATH env set");
        let first = std::env::split_paths(configured_path).next().unwrap();
        assert_eq!(first, bin_dir.canonicalize().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
