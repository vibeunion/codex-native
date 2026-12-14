//! Cross-platform background child-process helpers.
//!
//! On Windows, `codex-native.exe` runs under `windows_subsystem = "windows"`
//! without an attached console. Any console child (`cmd.exe`, `powershell.exe`,
//! `git.exe`, `gh.exe`, `python.exe`, MCP stdio servers, etc.) spawned without
//! `CREATE_NO_WINDOW` (`0x0800_0000`) causes Windows / Windows Terminal to pop
//! open a visible black console window that can also block on `CONIN$` or
//! Console QuickEdit mode.

/// Win32 `CREATE_NO_WINDOW` process creation flag (`0x0800_0000`).
pub const WINDOWS_CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
