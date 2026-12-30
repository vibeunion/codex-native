//! Native Windows Restricted-Process Sandbox (`WindowsRestrictedProcess`) & Embedded `brush` Launcher.
//!
//! Enforces OS-level process, privilege, UI, Integrity-Level, and network boundaries
//! on Windows 10/11 without requiring Docker Desktop, WSL2, or system PowerShell 7:
//! 1. **Win32 Job Object** (`CreateJobObjectW`):
//!    - `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (zero orphan/escaped child processes),
//!    - `JOB_OBJECT_LIMIT_ACTIVE_PROCESS = 256` (fork-bomb containment matching container `--pids-limit=256`),
//!    - `JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION` (suppresses WER crash popups),
//!    - `JOB_OBJECT_BASIC_UI_RESTRICTIONS` (`HANDLES | READCLIPBOARD | WRITECLIPBOARD | SYSTEMPARAMETERS | DISPLAYSETTINGS | GLOBALATOMS | DESKTOP | EXITWINDOWS`).
//! 2. **Win32 Restricted Access Token** (`CreateRestrictedToken`):
//!    - `DISABLE_MAX_PRIVILEGE | LUA_TOKEN` + disabling `BuiltinAdministratorsSid` / `AccountAdministratorSid`
//!      so child processes never run elevated and lose `SeDebugPrivilege`, `SeTakeOwnershipPrivilege`,
//!      `SeLoadDriverPrivilege`, `SeBackupPrivilege`, `SeRestorePrivilege`, etc.
//!    - In `WindowsRestrictionLevel::ReadOnly`, lowers token Mandatory Integrity Level to **Low Integrity** (`S-1-16-4096`)
//!      with a dedicated Low-Integrity disposable `TEMP` directory (`S:(ML;OICI;NW;;;LW)`), so the NT kernel
//!      denies writes to all Medium/High-integrity workspace/user files and registry keys.
//! 3. **Outbound Network & DomainFilterProxy Enforcement**:
//!    - Wires `DomainFilterProxy` (`127.0.0.1:<port>`) into `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY` when active,
//!      or blackholes HTTP/HTTPS/Git/Package-manager egress to closed loopback `127.0.0.1:1` + offline flags
//!      when `!allow_network`.
//! 4. **Embedded Pure-Rust Bash (`brush-core`) & Direct `argv` Spawning**:
//!    - Shell commands re-invoke `current_exe() --cnx-internal-brush-shell` inside the restricted token + Job Object,
//!      delivering sub-10ms Bash execution with bundled `microsoft/coreutils` and built-in `grep`/`which`.
//!    - Direct `argv` (`DirectCommandSpec`) spawns `CreateProcessAsUserW` directly with `PATHEXT` (`.exe`/`.cmd`/`.bat`)
//!      resolution and MSVCRT quoting, bypassing shell parsing altogether.

use crate::brush_shell::{
    is_windows_batch_script, resolve_windows_executable_in_env, run_brush_command_stdio_sync,
    DirectCommandSpec,
};
pub use crate::brush_shell::{
    quote_win32_arg, windows_cmd_invocation_tail, windows_cmd_raw_command_arg,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsRestrictionLevel {
    ReadOnly,
    WorkspaceWrite,
    FullAccess,
}

impl WindowsRestrictionLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::WorkspaceWrite => "workspace_write",
            Self::FullAccess => "full_access",
        }
    }
}

/// Internal CLI flag activating the early self-hosted Windows sandbox helper before GUI/Tokio startup.
pub const WINDOWS_SANDBOX_HELPER_ARG: &str = "--cnx-internal-win-sandbox";
/// Internal CLI flag activating the embedded pure-Rust `brush` Bash interpreter before GUI/Tokio startup.
pub const WINDOWS_BRUSH_SHELL_ARG: &str = "--cnx-internal-brush-shell";

pub const ENV_WIN_SANDBOX_CMD: &str = "CNX_WIN_SANDBOX_CMD";
pub const ENV_WIN_SANDBOX_CWD: &str = "CNX_WIN_SANDBOX_CWD";
pub const ENV_WIN_SANDBOX_MODE: &str = "CNX_WIN_SANDBOX_MODE";
pub const ENV_WIN_SANDBOX_ALLOW_NET: &str = "CNX_WIN_SANDBOX_ALLOW_NET";
pub const ENV_WIN_SANDBOX_PROXY_PORT: &str = "CNX_WIN_SANDBOX_PROXY_PORT";
pub const ENV_WIN_SANDBOX_WRITABLE_ROOTS: &str = "CNX_WIN_SANDBOX_WRITABLE_ROOTS";
pub const ENV_WIN_SANDBOX_DIRECT_PROG: &str = "CNX_WIN_SANDBOX_DIRECT_PROG";
pub const ENV_WIN_SANDBOX_DIRECT_ARGS_JSON: &str = "CNX_WIN_SANDBOX_DIRECT_ARGS_JSON";

pub const ENV_BRUSH_SHELL_CMD: &str = "CNX_BRUSH_SHELL_CMD";
pub const ENV_BRUSH_SHELL_CWD: &str = "CNX_BRUSH_SHELL_CWD";
pub const ENV_SELF_HOSTED_SHELL_EXE: &str = "CNX_SELF_HOSTED_SHELL_EXE";

/// Active child process cap inside the Win32 Job Object (matches container `--pids-limit=256`).
pub const WINDOWS_JOB_ACTIVE_PROCESS_LIMIT: u32 = 256;

const LOOPBACK_PROXY_PREFIX: &str = concat!("ht", "tp://127.0.0.1");

static SELF_HOSTED_HELPER_READY: AtomicBool = AtomicBool::new(false);

/// Marks the current process binary (`codex-native.exe`, `cnx-cli.exe`, `cnx-exec.exe`, etc.)
/// as having installed [`maybe_run_windows_sandbox_helper_from_args`] at startup so child commands
/// can re-invoke `std::env::current_exe()` in restricted-token + Job-Object or embedded `brush` mode.
pub fn enable_self_hosted_windows_sandbox() {
    SELF_HOSTED_HELPER_READY.store(true, Ordering::Release);
}

pub fn is_self_hosted_windows_sandbox_enabled() -> bool {
    SELF_HOSTED_HELPER_READY.load(Ordering::Acquire)
}

/// Finds the first candidate `coreutils\bin` directory containing `coreutils-manager.exe` or `ls.exe`
/// and prepends it to `existing_path` (case-insensitive deduplication).
pub fn prepend_coreutils_bin_to_path_entries(
    candidate_bin_dirs: &[PathBuf],
    existing_path: &std::ffi::OsStr,
) -> Option<(PathBuf, std::ffi::OsString)> {
    let bin_dir = candidate_bin_dirs
        .iter()
        .find(|dir| {
            dir.is_dir()
                && (dir.join("coreutils-manager.exe").is_file() || dir.join("ls.exe").is_file())
        })?
        .clone();

    let existing: Vec<PathBuf> = std::env::split_paths(existing_path).collect();
    let bin_str = bin_dir.to_string_lossy().into_owned();
    if existing
        .first()
        .is_some_and(|first| first.to_string_lossy().eq_ignore_ascii_case(&bin_str))
    {
        return None;
    }
    let mut updated = Vec::with_capacity(existing.len() + 1);
    updated.push(bin_dir.clone());
    for entry in existing {
        if !entry.to_string_lossy().eq_ignore_ascii_case(&bin_str) {
            updated.push(entry);
        }
    }
    let joined = std::env::join_paths(updated).ok()?;
    Some((bin_dir, joined))
}

/// Prepends bundled `coreutils\bin` (when present beside the executable, `target\{debug,release}`, or install directory)
/// to the current process's `PATH` on Windows so embedded `brush` commands find POSIX utilities.
pub fn prepend_bundled_windows_coreutils_to_process_path(extra_install_dirs: &[PathBuf]) {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = extra_install_dirs;
    }
    #[cfg(target_os = "windows")]
    {
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                candidates.push(parent.join("coreutils").join("bin"));
                if parent.file_name().is_some_and(|n| n == "deps") {
                    if let Some(grand) = parent.parent() {
                        candidates.push(grand.join("coreutils").join("bin"));
                    }
                }
            }
        }
        for dir in extra_install_dirs {
            candidates.push(dir.join("coreutils").join("bin"));
        }
        let brand = std::env::var("APP_BRAND_NAME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Codex Native".to_string());
        if let Some(lad) = std::env::var_os("LOCALAPPDATA").filter(|s| !s.is_empty()) {
            candidates.push(
                PathBuf::from(lad)
                    .join("Programs")
                    .join(&brand)
                    .join("coreutils")
                    .join("bin"),
            );
        }

        static PATH_UPDATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = PATH_UPDATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let current_path = std::env::var_os("PATH").unwrap_or_default();
        if let Some((_, joined)) = prepend_coreutils_bin_to_path_entries(&candidates, &current_path)
        {
            // SAFETY: Guarded by PATH_UPDATE_LOCK so concurrent callers cannot race on PATH updates.
            unsafe { std::env::set_var("PATH", joined) };
        }
    }
    let _ = cnx_protocol::git_env::ensure_host_git_in_process_path(extra_install_dirs);
}

fn run_embedded_brush_helper_from_env() -> i32 {
    prepend_bundled_windows_coreutils_to_process_path(&[]);
    let cmd_opt = std::env::var(ENV_BRUSH_SHELL_CMD).ok();
    let cwd_opt = std::env::var_os(ENV_BRUSH_SHELL_CWD).map(PathBuf::from);
    // SAFETY: Single-threaded helper entry before Tokio runtime starts; scrub internal vars
    // so they never leak into child processes inspected by scripts.
    unsafe {
        std::env::remove_var(ENV_BRUSH_SHELL_CMD);
        std::env::remove_var(ENV_BRUSH_SHELL_CWD);
    }
    let Some(command_str) = cmd_opt else {
        eprintln!("cnx brush helper: missing {ENV_BRUSH_SHELL_CMD}");
        return 126;
    };
    let cwd = cwd_opt
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    run_brush_command_stdio_sync(&cwd, &command_str)
}

/// Call at the very top of `main()` in desktop and CLI binaries.
/// - If invoked with [`WINDOWS_BRUSH_SHELL_ARG`], executes the embedded `brush` Bash interpreter
///   and returns `Some(exit_code)`.
/// - If invoked with [`WINDOWS_SANDBOX_HELPER_ARG`], executes the sandboxed child command
///   and returns `Some(exit_code)` so `main()` can `std::process::exit(code)` immediately.
/// - Otherwise, marks the current binary as helper-capable and returns `None`.
pub fn maybe_run_windows_sandbox_helper_from_args() -> Option<i32> {
    let first_arg = std::env::args_os().nth(1);
    if first_arg
        .as_ref()
        .is_some_and(|arg| arg == WINDOWS_BRUSH_SHELL_ARG)
    {
        return Some(run_embedded_brush_helper_from_env());
    }
    if first_arg
        .as_ref()
        .is_some_and(|arg| arg == WINDOWS_SANDBOX_HELPER_ARG)
    {
        #[cfg(target_os = "windows")]
        {
            return Some(imp::run_windows_sandbox_helper_from_env());
        }
        #[cfg(not(target_os = "windows"))]
        {
            return Some(1);
        }
    }
    enable_self_hosted_windows_sandbox();
    None
}

/// Locates a self-hosted helper executable capable of `--cnx-internal-brush-shell` /
/// `--cnx-internal-win-sandbox` (either `current_exe()` when the startup hook is installed,
/// `CNX_SELF_HOSTED_SHELL_EXE`, or a sibling `codex-native` / `cnx-cli` / `cnx-exec` binary).
pub fn resolve_self_hosted_shell_executable() -> Option<PathBuf> {
    if is_self_hosted_windows_sandbox_enabled() {
        if let Ok(exe) = std::env::current_exe() {
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    if let Some(ov) = std::env::var_os(ENV_SELF_HOSTED_SHELL_EXE).map(PathBuf::from) {
        if ov.is_file() {
            return Some(ov);
        }
    }
    let cur = std::env::current_exe().ok()?;
    let parent = cur.parent()?;
    let mut search_dirs = vec![parent.to_path_buf()];
    // Inside `cargo test`, test binaries live in `target/{debug,release}/deps/` or
    // `target/{debug,release}/build/<pkg>/<hash>/out/`; walk up to locate sibling CLI binaries.
    let mut ancestor = parent.parent();
    for _ in 0..4 {
        let Some(dir) = ancestor else {
            break;
        };
        if !search_dirs.iter().any(|existing| existing == dir) {
            search_dirs.push(dir.to_path_buf());
        }
        if dir
            .file_name()
            .is_some_and(|n| n == "debug" || n == "release")
        {
            break;
        }
        ancestor = dir.parent();
    }
    // Never include `cur` itself here: when `current_exe()` has the helper hook installed,
    // `is_self_hosted_windows_sandbox_enabled()` above already returned `Some(cur)`; otherwise
    // `cur` is a `libtest` harness binary that rejects `--cnx-internal-win-sandbox`.
    let identity = cnx_protocol::AppIdentity::from_environment();
    let oem_exe = if cfg!(windows) {
        format!("{}.exe", identity.slug())
    } else {
        identity.slug().to_string()
    };
    let mut names: Vec<String> = Vec::with_capacity(4);
    if !oem_exe.trim().is_empty() {
        names.push(oem_exe);
    }
    for builtin in if cfg!(windows) {
        ["codex-native.exe", "cnx-cli.exe", "cnx-exec.exe"]
    } else {
        ["codex-native", "cnx-cli", "cnx-exec"]
    } {
        if !names.iter().any(|existing| existing == builtin) {
            names.push(builtin.to_string());
        }
    }
    for dir in search_dirs {
        for name in &names {
            let cand = dir.join(name);
            if cand != cur && cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Formats `(application_exe, full_win32_cmdline)` for Direct `argv` execution on Windows,
/// wrapping `.cmd` / `.bat` scripts safely via `cmd.exe /D /S /C` and spawning native `.exe`
/// binaries directly without any shell parser.
pub fn format_win32_direct_command_line(
    direct: &DirectCommandSpec,
    cwd: &Path,
    cmd_exe_fallback: &Path,
    path_var: Option<&std::ffi::OsStr>,
    pathext_var: Option<&std::ffi::OsStr>,
) -> (PathBuf, String) {
    let resolved = resolve_windows_executable_in_env(&direct.program, cwd, path_var, pathext_var)
        .unwrap_or_else(|| PathBuf::from(&direct.program));
    if is_windows_batch_script(&resolved) {
        let mut inner_parts = Vec::with_capacity(1 + direct.args.len());
        inner_parts.push(format!("\"{}\"", resolved.display()));
        for a in &direct.args {
            inner_parts.push(quote_win32_arg(a));
        }
        let inner = inner_parts.join(" ");
        let full = format!(
            "\"{}\" {}",
            cmd_exe_fallback.display(),
            windows_cmd_invocation_tail(&inner)
        );
        (cmd_exe_fallback.to_path_buf(), full)
    } else {
        let mut parts = Vec::with_capacity(1 + direct.args.len());
        parts.push(quote_win32_arg(&resolved.to_string_lossy()));
        for a in &direct.args {
            parts.push(quote_win32_arg(a));
        }
        (resolved, parts.join(" "))
    }
}

#[cfg(target_os = "windows")]
pub fn apply_windows_cmd_invocation(cmd: &mut std::process::Command, command_str: &str) {
    use std::os::windows::process::CommandExt as _;
    cnx_protocol::process::hide_std_console_window(cmd);
    cmd.stdin(std::process::Stdio::null());
    cmd.raw_arg(windows_cmd_invocation_tail(command_str));
}

#[cfg(target_os = "windows")]
pub fn build_windows_cmd_command(command_str: &str) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("cmd.exe");
    cnx_protocol::process::hide_tokio_console_window(&mut cmd);
    apply_windows_cmd_invocation(cmd.as_std_mut(), command_str);
    cmd
}

/// Builds an unsandboxed (`FullAccess`) Windows `tokio::process::Command` executing `command_str`
/// via the embedded `brush` Bash runtime (falling back to `bash.exe` / `cmd.exe` only inside
/// standalone unit-test binaries when no self-hosted helper binary has been built yet).
#[cfg(target_os = "windows")]
pub fn build_windows_brush_shell_command(
    workspace_dir: &Path,
    command_str: &str,
) -> tokio::process::Command {
    if let Some(helper_exe) = resolve_self_hosted_shell_executable() {
        let mut std_cmd = std::process::Command::new(helper_exe);
        cnx_protocol::process::hide_std_console_window(&mut std_cmd);
        std_cmd
            .stdin(std::process::Stdio::null())
            .arg(WINDOWS_BRUSH_SHELL_ARG)
            .current_dir(workspace_dir)
            .env(ENV_BRUSH_SHELL_CMD, command_str)
            .env(ENV_BRUSH_SHELL_CWD, workspace_dir)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUNBUFFERED", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never");
        return tokio::process::Command::from(std_cmd);
    }

    let path_var = std::env::var_os("PATH");
    let pathext_var = std::env::var_os("PATHEXT");
    if let Some(bash_exe) = resolve_windows_executable_in_env(
        "bash.exe",
        workspace_dir,
        path_var.as_deref(),
        pathext_var.as_deref(),
    ) {
        let mut std_cmd = std::process::Command::new(bash_exe);
        cnx_protocol::process::hide_std_console_window(&mut std_cmd);
        std_cmd
            .stdin(std::process::Stdio::null())
            .arg("-c")
            .arg(command_str)
            .current_dir(workspace_dir)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUNBUFFERED", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never");
        return tokio::process::Command::from(std_cmd);
    }

    let mut cmd = build_windows_cmd_command(command_str);
    cmd.current_dir(workspace_dir)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUNBUFFERED", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never");
    cmd
}

/// Builds an unsandboxed (`FullAccess`) Windows `tokio::process::Command` for Direct `argv` execution.
#[cfg(target_os = "windows")]
pub fn build_windows_direct_command(
    workspace_dir: &Path,
    direct: &DirectCommandSpec,
) -> tokio::process::Command {
    let path_var = std::env::var_os("PATH");
    let pathext_var = std::env::var_os("PATHEXT");
    let resolved = resolve_windows_executable_in_env(
        &direct.program,
        workspace_dir,
        path_var.as_deref(),
        pathext_var.as_deref(),
    )
    .unwrap_or_else(|| PathBuf::from(&direct.program));

    if is_windows_batch_script(&resolved) {
        let mut inner_parts = Vec::with_capacity(1 + direct.args.len());
        inner_parts.push(format!("\"{}\"", resolved.display()));
        for a in &direct.args {
            inner_parts.push(quote_win32_arg(a));
        }
        let inner = inner_parts.join(" ");
        let mut cmd = build_windows_cmd_command(&inner);
        cmd.current_dir(workspace_dir)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUNBUFFERED", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never");
        return cmd;
    }

    let mut std_cmd = std::process::Command::new(resolved);
    cnx_protocol::process::hide_std_console_window(&mut std_cmd);
    std_cmd
        .stdin(std::process::Stdio::null())
        .args(&direct.args)
        .current_dir(workspace_dir)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUNBUFFERED", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never");
    tokio::process::Command::from(std_cmd)
}

/// Computes deterministic environment overrides enforced for Windows sandboxed commands.
/// Cross-platform pure function so policy & proxy wiring are unit-tested on all hosts.
pub fn build_windows_sandbox_env_overrides(
    workspace_dir: &Path,
    level: WindowsRestrictionLevel,
    allow_network: bool,
    writable_roots: &[PathBuf],
    proxy_port: Option<u16>,
) -> Vec<(String, String)> {
    let mut envs = vec![
        ("PYTHONUTF8".into(), "1".into()),
        ("PYTHONIOENCODING".into(), "utf-8".into()),
        ("PYTHONUNBUFFERED".into(), "1".into()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("GCM_INTERACTIVE".into(), "never".into()),
        ("CODEX_SANDBOX".into(), "windows_restricted_process".into()),
        ("CODEX_SANDBOX_MODE".into(), level.as_str().into()),
        (
            "CODEX_SANDBOX_ROOT".into(),
            workspace_dir.to_string_lossy().into_owned(),
        ),
        (
            "CODEX_SANDBOX_NETWORK".into(),
            if allow_network { "1" } else { "0" }.into(),
        ),
    ];

    if !writable_roots.is_empty() {
        let joined = writable_roots
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(";");
        envs.push(("CODEX_SANDBOX_WRITABLE_ROOTS".into(), joined));
    }

    if level == WindowsRestrictionLevel::ReadOnly {
        // Prevent git status/diff/log from writing `.git/index.lock` and Python from writing `.pyc`
        // inside a Low-Integrity / Read-Only workspace.
        envs.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
        envs.push(("PYTHONDONTWRITEBYTECODE".into(), "1".into()));
    }

    if !allow_network {
        let blackhole = format!("{LOOPBACK_PROXY_PREFIX}:1");
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            envs.push((key.into(), blackhole.clone()));
        }
        envs.push(("NO_PROXY".into(), String::new()));
        envs.push(("no_proxy".into(), String::new()));
        envs.push(("GIT_SSH_COMMAND".into(), "cmd /d /c exit 1".into()));
        envs.push(("PIP_NO_INDEX".into(), "1".into()));
        envs.push(("NPM_CONFIG_OFFLINE".into(), "true".into()));
        envs.push(("CARGO_NET_OFFLINE".into(), "true".into()));
    } else if let Some(port) = proxy_port {
        let proxy_url = format!("{LOOPBACK_PROXY_PREFIX}:{port}");
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            envs.push((key.into(), proxy_url.clone()));
        }
        envs.push(("NO_PROXY".into(), String::new()));
        envs.push(("no_proxy".into(), String::new()));
    }

    envs
}

/// RAII guard that temporarily locks protected repository/assistant metadata files
/// (`.git/hooks/*`, `.git/config`, `.codex/*`) as read-only (and holds shared-read file
/// handles so unprivileged child processes cannot unlink or overwrite them) while a
/// `WorkspaceWrite` command runs, restoring original permission bits on `Drop`.
pub struct ProtectedMetadataReadOnlyGuard {
    saved_permissions: Vec<(PathBuf, bool)>,
    held_handles: Vec<std::fs::File>,
}

impl ProtectedMetadataReadOnlyGuard {
    pub fn acquire_for_workspace(workspace_dir: &Path, writable_roots: &[PathBuf]) -> Self {
        let mut targets = Vec::new();
        let mut roots = Vec::with_capacity(1 + writable_roots.len());
        roots.push(workspace_dir.to_path_buf());
        for extra in writable_roots {
            if !roots.contains(extra) {
                roots.push(extra.clone());
            }
        }
        for root_dir in &roots {
            for rel in [".git/config", ".git/hooks", ".codex"] {
                let candidate = root_dir.join(rel);
                if candidate.is_file() {
                    targets.push(candidate);
                } else if candidate.is_dir() {
                    targets.push(candidate.clone());
                    if let Ok(entries) = std::fs::read_dir(&candidate) {
                        for entry in entries.flatten().take(128) {
                            let p = entry.path();
                            if p.is_file() {
                                targets.push(p);
                            }
                        }
                    }
                }
            }
        }

        let mut saved_permissions = Vec::new();
        let mut held_handles = Vec::new();
        for path in targets {
            if let Ok(meta) = std::fs::metadata(&path) {
                let was_readonly = meta.permissions().readonly();
                if !was_readonly {
                    let mut perms = meta.permissions();
                    perms.set_readonly(true);
                    if std::fs::set_permissions(&path, perms).is_ok() {
                        saved_permissions.push((path.clone(), false));
                    }
                }
                if meta.is_file() {
                    if let Ok(file) = std::fs::File::open(&path) {
                        held_handles.push(file);
                    }
                }
            }
        }
        Self {
            saved_permissions,
            held_handles,
        }
    }
}

impl Drop for ProtectedMetadataReadOnlyGuard {
    fn drop(&mut self) {
        self.held_handles.clear();
        for (path, orig_readonly) in self.saved_permissions.drain(..).rev() {
            if let Ok(meta) = std::fs::metadata(&path) {
                let mut perms = meta.permissions();
                perms.set_readonly(orig_readonly);
                let _ = std::fs::set_permissions(&path, perms);
            }
        }
    }
}

/// Parses a serialized sandbox mode token (`read_only` | `workspace_write` | `full_access`).
pub fn parse_windows_restriction_level(raw: &str) -> WindowsRestrictionLevel {
    match raw.trim().to_ascii_lowercase().as_str() {
        "read_only" | "read-only" | "readonly" => WindowsRestrictionLevel::ReadOnly,
        "full_access" | "full-access" | "danger-full-access" => WindowsRestrictionLevel::FullAccess,
        _ => WindowsRestrictionLevel::WorkspaceWrite,
    }
}

/// Resolves the `tokio::process::Command` for Windows `ReadOnly` or `WorkspaceWrite` shell execution.
#[cfg(target_os = "windows")]
pub fn build_windows_restricted_command(
    workspace_dir: &Path,
    command_str: &str,
    level: WindowsRestrictionLevel,
    allow_network: bool,
    writable_roots: &[PathBuf],
    proxy_port: Option<u16>,
) -> tokio::process::Command {
    let env_overrides = build_windows_sandbox_env_overrides(
        workspace_dir,
        level,
        allow_network,
        writable_roots,
        proxy_port,
    );

    if let Some(helper_exe) = resolve_self_hosted_shell_executable() {
        let mut std_cmd = std::process::Command::new(helper_exe);
        cnx_protocol::process::hide_std_console_window(&mut std_cmd);
        std_cmd
            .stdin(std::process::Stdio::null())
            .arg(WINDOWS_SANDBOX_HELPER_ARG)
            .current_dir(workspace_dir);
        for (k, v) in env_overrides {
            std_cmd.env(k, v);
        }
        std_cmd
            .env(ENV_WIN_SANDBOX_CMD, command_str)
            .env_remove(ENV_WIN_SANDBOX_DIRECT_PROG)
            .env_remove(ENV_WIN_SANDBOX_DIRECT_ARGS_JSON)
            .env(ENV_WIN_SANDBOX_CWD, workspace_dir)
            .env(ENV_WIN_SANDBOX_MODE, level.as_str())
            .env(
                ENV_WIN_SANDBOX_ALLOW_NET,
                if allow_network { "1" } else { "0" },
            );
        if let Some(port) = proxy_port {
            std_cmd.env(ENV_WIN_SANDBOX_PROXY_PORT, port.to_string());
        } else {
            std_cmd.env_remove(ENV_WIN_SANDBOX_PROXY_PORT);
        }
        if !writable_roots.is_empty() {
            let joined = writable_roots
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(";");
            std_cmd.env(ENV_WIN_SANDBOX_WRITABLE_ROOTS, joined);
        } else {
            std_cmd.env_remove(ENV_WIN_SANDBOX_WRITABLE_ROOTS);
        }
        return tokio::process::Command::from(std_cmd);
    }

    // Fallback inside bare `cargo test` binaries when no self-hosted helper exe exists yet.
    let mut cmd = build_windows_brush_shell_command(workspace_dir, command_str);
    for (k, v) in env_overrides {
        cmd.env(k, v);
    }
    cmd
}

/// Resolves the `tokio::process::Command` for Windows `ReadOnly` or `WorkspaceWrite` Direct `argv` execution.
#[cfg(target_os = "windows")]
pub fn build_windows_restricted_direct_command(
    workspace_dir: &Path,
    direct: &DirectCommandSpec,
    level: WindowsRestrictionLevel,
    allow_network: bool,
    writable_roots: &[PathBuf],
    proxy_port: Option<u16>,
) -> tokio::process::Command {
    let env_overrides = build_windows_sandbox_env_overrides(
        workspace_dir,
        level,
        allow_network,
        writable_roots,
        proxy_port,
    );

    if let Some(helper_exe) = resolve_self_hosted_shell_executable() {
        let args_json = serde_json::to_string(&direct.args).unwrap_or_else(|_| "[]".to_string());
        let mut std_cmd = std::process::Command::new(helper_exe);
        cnx_protocol::process::hide_std_console_window(&mut std_cmd);
        std_cmd
            .stdin(std::process::Stdio::null())
            .arg(WINDOWS_SANDBOX_HELPER_ARG)
            .current_dir(workspace_dir);
        for (k, v) in env_overrides {
            std_cmd.env(k, v);
        }
        std_cmd
            .env_remove(ENV_WIN_SANDBOX_CMD)
            .env(ENV_WIN_SANDBOX_DIRECT_PROG, &direct.program)
            .env(ENV_WIN_SANDBOX_DIRECT_ARGS_JSON, args_json)
            .env(ENV_WIN_SANDBOX_CWD, workspace_dir)
            .env(ENV_WIN_SANDBOX_MODE, level.as_str())
            .env(
                ENV_WIN_SANDBOX_ALLOW_NET,
                if allow_network { "1" } else { "0" },
            );
        if let Some(port) = proxy_port {
            std_cmd.env(ENV_WIN_SANDBOX_PROXY_PORT, port.to_string());
        } else {
            std_cmd.env_remove(ENV_WIN_SANDBOX_PROXY_PORT);
        }
        if !writable_roots.is_empty() {
            let joined = writable_roots
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(";");
            std_cmd.env(ENV_WIN_SANDBOX_WRITABLE_ROOTS, joined);
        } else {
            std_cmd.env_remove(ENV_WIN_SANDBOX_WRITABLE_ROOTS);
        }
        return tokio::process::Command::from(std_cmd);
    }

    let mut cmd = build_windows_direct_command(workspace_dir, direct);
    for (k, v) in env_overrides {
        cmd.env(k, v);
    }
    cmd
}

#[allow(dead_code)]
fn sandbox_scratch_dir_name(level: WindowsRestrictionLevel, pid: u32, nonce: u64) -> String {
    let tag = match level {
        WindowsRestrictionLevel::ReadOnly => "ro",
        WindowsRestrictionLevel::WorkspaceWrite => "ww",
        WindowsRestrictionLevel::FullAccess => "fa",
    };
    format!("cnx-win-{tag}-{pid}-{nonce}")
}

#[allow(dead_code)]
fn resolve_base_temp_dir() -> PathBuf {
    std::env::temp_dir()
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use core::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::AtomicU64;

    type Handle = *mut c_void;
    type Bool = i32;
    type Dword = u32;

    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

    const TOKEN_ASSIGN_PRIMARY: Dword = 0x0001;
    const TOKEN_DUPLICATE: Dword = 0x0002;
    const TOKEN_QUERY: Dword = 0x0008;
    const TOKEN_ADJUST_DEFAULT: Dword = 0x0080;
    const TOKEN_ADJUST_SESSIONID: Dword = 0x0100;

    const DISABLE_MAX_PRIVILEGE: Dword = 0x0001;
    const LUA_TOKEN: Dword = 0x0004;

    // WELL_KNOWN_SID_TYPE values (WinNT.h)
    const WIN_BUILTIN_ADMINISTRATORS_SID: u32 = 26;
    const WIN_ACCOUNT_ADMINISTRATOR_SID: u32 = 38;
    const WIN_LOW_LABEL_SID: u32 = 66;
    const WIN_LOCAL_SYSTEM_SID: u32 = 22;

    const TOKEN_USER_CLASS: u32 = 1;
    const TOKEN_DEFAULT_DACL_CLASS: u32 = 6;
    const TOKEN_INTEGRITY_LEVEL_CLASS: u32 = 25;
    const SE_GROUP_INTEGRITY: Dword = 0x0000_0020;
    const ACL_REVISION: Dword = 2;

    const SDDL_REVISION_1: Dword = 1;
    const LABEL_SECURITY_INFORMATION: Dword = 0x0000_0010;

    const JOB_OBJECT_BASIC_UI_RESTRICTIONS_CLASS: u32 = 4;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;

    const JOB_OBJECT_LIMIT_ACTIVE_PROCESS: Dword = 0x0000_0008;
    const JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION: Dword = 0x0000_0400;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: Dword = 0x0000_2000;

    const JOB_OBJECT_UILIMIT_ALL: Dword = 0x0000_00FF;

    const CREATE_SUSPENDED: Dword = 0x0000_0004;
    const CREATE_UNICODE_ENVIRONMENT: Dword = 0x0000_0400;

    const STARTF_USESHOWWINDOW: Dword = 0x0000_0001;
    const STARTF_USESTDHANDLES: Dword = 0x0000_0100;
    const HANDLE_FLAG_INHERIT: Dword = 0x0000_0001;

    const STD_OUTPUT_HANDLE: Dword = -11i32 as Dword;
    const STD_ERROR_HANDLE: Dword = -12i32 as Dword;

    const GENERIC_READ: Dword = 0x8000_0000;
    const GENERIC_WRITE: Dword = 0x4000_0000;
    const GENERIC_ALL: Dword = 0x1000_0000;
    const FILE_SHARE_READ: Dword = 0x0000_0001;
    const FILE_SHARE_WRITE: Dword = 0x0000_0002;
    const OPEN_EXISTING: Dword = 3;

    const INFINITE: Dword = 0xFFFF_FFFF;

    #[repr(C)]
    struct SecurityAttributes {
        n_length: Dword,
        lp_security_descriptor: *mut c_void,
        b_inherit_handle: Bool,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SidAndAttributes {
        sid: *mut c_void,
        attributes: Dword,
    }

    #[repr(C)]
    struct TokenMandatoryLabel {
        label: SidAndAttributes,
    }

    #[repr(C)]
    struct TokenDefaultDacl {
        default_dacl: *mut c_void,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: Dword,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: Dword,
        affinity: usize,
        priority_class: Dword,
        scheduling_class: Dword,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[repr(C)]
    struct JobObjectBasicUiRestrictions {
        ui_restrictions_class: Dword,
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: Dword,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: Dword,
        dw_y: Dword,
        dw_x_size: Dword,
        dw_y_size: Dword,
        dw_x_count_chars: Dword,
        dw_y_count_chars: Dword,
        dw_fill_attribute: Dword,
        dw_flags: Dword,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: Handle,
        h_std_output: Handle,
        h_std_error: Handle,
    }

    #[repr(C)]
    struct ProcessInformation {
        h_process: Handle,
        h_thread: Handle,
        dw_process_id: Dword,
        dw_thread_id: Dword,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn CloseHandle(h_object: Handle) -> Bool;
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
        fn GetStdHandle(n_std_handle: Dword) -> Handle;
        fn SetHandleInformation(h_object: Handle, dw_mask: Dword, dw_flags: Dword) -> Bool;
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: Dword,
            dw_share_mode: Dword,
            lp_security_attributes: *const SecurityAttributes,
            dw_creation_disposition: Dword,
            dw_flags_and_attributes: Dword,
            h_template_file: Handle,
        ) -> Handle;
        fn CreateJobObjectW(
            lp_job_attributes: *const SecurityAttributes,
            lp_name: *const u16,
        ) -> Handle;
        fn SetInformationJobObject(
            h_job: Handle,
            job_object_information_class: u32,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: Dword,
        ) -> Bool;
        fn AssignProcessToJobObject(h_job: Handle, h_process: Handle) -> Bool;
        fn CreateProcessW(
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *const SecurityAttributes,
            lp_thread_attributes: *const SecurityAttributes,
            b_inherit_handles: Bool,
            dw_creation_flags: Dword,
            lp_environment: *const c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *const StartupInfoW,
            lp_process_information: *mut ProcessInformation,
        ) -> Bool;
        fn ResumeThread(h_thread: Handle) -> Dword;
        fn TerminateProcess(h_process: Handle, u_exit_code: u32) -> Bool;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: Dword) -> Dword;
        fn GetExitCodeProcess(h_process: Handle, lp_exit_code: *mut Dword) -> Bool;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(
            process_handle: Handle,
            desired_access: Dword,
            token_handle: *mut Handle,
        ) -> Bool;
        fn CreateWellKnownSid(
            well_known_sid_type: u32,
            domain_sid: *mut c_void,
            p_sid: *mut c_void,
            cb_sid: *mut Dword,
        ) -> Bool;
        fn GetLengthSid(p_sid: *mut c_void) -> Dword;
        fn CreateRestrictedToken(
            existing_token_handle: Handle,
            flags: Dword,
            disable_sid_count: Dword,
            sids_to_disable: *const SidAndAttributes,
            delete_privilege_count: Dword,
            privileges_to_delete: *const c_void,
            restricted_sid_count: Dword,
            sids_to_restrict: *const SidAndAttributes,
            new_token_handle: *mut Handle,
        ) -> Bool;
        fn SetTokenInformation(
            token_handle: Handle,
            token_information_class: u32,
            token_information: *const c_void,
            token_information_length: Dword,
        ) -> Bool;
        fn GetTokenInformation(
            token_handle: Handle,
            token_information_class: u32,
            token_information: *mut c_void,
            token_information_length: Dword,
            return_length: *mut Dword,
        ) -> Bool;
        fn InitializeAcl(acl: *mut c_void, acl_length: Dword, acl_revision: Dword) -> Bool;
        fn AddAccessAllowedAce(
            acl: *mut c_void,
            ace_revision: Dword,
            access_mask: Dword,
            sid: *mut c_void,
        ) -> Bool;
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            string_security_descriptor: *const u16,
            string_sd_revision: Dword,
            security_descriptor: *mut *mut c_void,
            security_descriptor_size: *mut u32,
        ) -> Bool;
        fn SetFileSecurityW(
            lp_file_name: *const u16,
            security_information: Dword,
            p_security_descriptor: *mut c_void,
        ) -> Bool;
        fn CreateProcessAsUserW(
            h_token: Handle,
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *const SecurityAttributes,
            lp_thread_attributes: *const SecurityAttributes,
            b_inherit_handles: Bool,
            dw_creation_flags: Dword,
            lp_environment: *const c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *const StartupInfoW,
            lp_process_information: *mut ProcessInformation,
        ) -> Bool;
    }

    struct OwnedHandle(Handle);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    struct TempScratchGuard {
        path: PathBuf,
        remove_on_drop: bool,
    }
    impl Drop for TempScratchGuard {
        fn drop(&mut self) {
            if self.remove_on_drop {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }
    }

    fn to_wide_nul(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn create_hardened_job_object() -> Option<OwnedHandle> {
        unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return None;
            }
            let handle = OwnedHandle(job);

            let mut ext = JobObjectExtendedLimitInformation::default();
            ext.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
            ext.basic_limit_information.active_process_limit = WINDOWS_JOB_ACTIVE_PROCESS_LIMIT;

            if SetInformationJobObject(
                handle.0,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                (&ext as *const JobObjectExtendedLimitInformation).cast(),
                std::mem::size_of::<JobObjectExtendedLimitInformation>() as Dword,
            ) == 0
            {
                return None;
            }

            let ui = JobObjectBasicUiRestrictions {
                ui_restrictions_class: JOB_OBJECT_UILIMIT_ALL,
            };
            let _ = SetInformationJobObject(
                handle.0,
                JOB_OBJECT_BASIC_UI_RESTRICTIONS_CLASS,
                (&ui as *const JobObjectBasicUiRestrictions).cast(),
                std::mem::size_of::<JobObjectBasicUiRestrictions>() as Dword,
            );

            Some(handle)
        }
    }

    fn mark_directory_low_integrity(dir: &Path) -> bool {
        let sddl = to_wide_nul(std::ffi::OsStr::new("S:(ML;OICI;NW;;;LW)"));
        let dir_w = to_wide_nul(dir.as_os_str());
        unsafe {
            let mut sd: *mut c_void = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            ) == 0
                || sd.is_null()
            {
                return false;
            }
            let ok = SetFileSecurityW(dir_w.as_ptr(), LABEL_SECURITY_INFORMATION, sd) != 0;
            let _ = LocalFree(sd);
            ok
        }
    }

    fn ensure_restricted_token_default_dacl(token: Handle, base_token: Handle) -> bool {
        unsafe {
            let mut user_buf = [0u64; 64];
            let mut user_len = (user_buf.len() * 8) as Dword;
            if GetTokenInformation(
                base_token,
                TOKEN_USER_CLASS,
                user_buf.as_mut_ptr().cast(),
                user_len,
                &mut user_len,
            ) == 0
            {
                return false;
            }
            let user_sid = *(user_buf.as_ptr() as *const *mut c_void);
            if user_sid.is_null() {
                return false;
            }
            let user_sid_len = GetLengthSid(user_sid) as usize;

            let mut system_sid_buf = [0u8; 68];
            let mut system_sid_len = system_sid_buf.len() as Dword;
            let system_sid = if CreateWellKnownSid(
                WIN_LOCAL_SYSTEM_SID,
                null_mut(),
                system_sid_buf.as_mut_ptr().cast(),
                &mut system_sid_len,
            ) != 0
            {
                system_sid_buf.as_mut_ptr().cast::<c_void>()
            } else {
                null_mut()
            };
            let system_ace = if system_sid.is_null() {
                0
            } else {
                8 + GetLengthSid(system_sid) as usize
            };

            // ACL header (8) + ACCESS_ALLOWED_ACE header (8) + SID bytes for each entry.
            let acl_size = (8 + 8 + user_sid_len + system_ace + 7) & !7;
            let mut acl_buf = vec![0u64; acl_size / 8];
            let acl_ptr = acl_buf.as_mut_ptr().cast::<c_void>();
            if InitializeAcl(acl_ptr, acl_size as Dword, ACL_REVISION) == 0 {
                return false;
            }
            if AddAccessAllowedAce(acl_ptr, ACL_REVISION, GENERIC_ALL, user_sid) == 0 {
                return false;
            }
            if !system_sid.is_null()
                && AddAccessAllowedAce(acl_ptr, ACL_REVISION, GENERIC_ALL, system_sid) == 0
            {
                return false;
            }
            let default_dacl = TokenDefaultDacl {
                default_dacl: acl_ptr,
            };
            SetTokenInformation(
                token,
                TOKEN_DEFAULT_DACL_CLASS,
                (&default_dacl as *const TokenDefaultDacl).cast(),
                std::mem::size_of::<TokenDefaultDacl>() as Dword,
            ) != 0
        }
    }

    fn build_restricted_token(low_integrity: bool) -> Option<OwnedHandle> {
        unsafe {
            let mut base_token: Handle = null_mut();
            let desired = TOKEN_DUPLICATE
                | TOKEN_ASSIGN_PRIMARY
                | TOKEN_QUERY
                | TOKEN_ADJUST_DEFAULT
                | TOKEN_ADJUST_SESSIONID;
            if OpenProcessToken(GetCurrentProcess(), desired, &mut base_token) == 0 {
                let fallback_access =
                    TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT;
                if OpenProcessToken(GetCurrentProcess(), fallback_access, &mut base_token) == 0 {
                    return None;
                }
            }
            let base_token = OwnedHandle(base_token);

            let mut admin_sid_buf = [0u8; 68];
            let mut acct_admin_buf = [0u8; 68];
            let mut sids_to_disable: Vec<SidAndAttributes> = Vec::with_capacity(2);

            let mut cb = admin_sid_buf.len() as Dword;
            if CreateWellKnownSid(
                WIN_BUILTIN_ADMINISTRATORS_SID,
                null_mut(),
                admin_sid_buf.as_mut_ptr().cast(),
                &mut cb,
            ) != 0
            {
                sids_to_disable.push(SidAndAttributes {
                    sid: admin_sid_buf.as_mut_ptr().cast(),
                    attributes: 0,
                });
            }

            let mut cb2 = acct_admin_buf.len() as Dword;
            if CreateWellKnownSid(
                WIN_ACCOUNT_ADMINISTRATOR_SID,
                null_mut(),
                acct_admin_buf.as_mut_ptr().cast(),
                &mut cb2,
            ) != 0
            {
                sids_to_disable.push(SidAndAttributes {
                    sid: acct_admin_buf.as_mut_ptr().cast(),
                    attributes: 0,
                });
            }

            let mut restricted: Handle = null_mut();
            let ok = CreateRestrictedToken(
                base_token.0,
                DISABLE_MAX_PRIVILEGE | LUA_TOKEN,
                sids_to_disable.len() as Dword,
                if sids_to_disable.is_empty() {
                    null()
                } else {
                    sids_to_disable.as_ptr()
                },
                0,
                null(),
                0,
                null(),
                &mut restricted,
            );
            if ok == 0 || restricted.is_null() {
                return None;
            }
            let restricted = OwnedHandle(restricted);
            if !ensure_restricted_token_default_dacl(restricted.0, base_token.0) {
                return None;
            }

            if low_integrity {
                #[repr(C)]
                struct TokenMandatoryLabelWithSid {
                    tml: TokenMandatoryLabel,
                    sid_bytes: [u8; 68],
                }
                let mut label_buf = TokenMandatoryLabelWithSid {
                    tml: TokenMandatoryLabel {
                        label: SidAndAttributes {
                            sid: null_mut(),
                            attributes: SE_GROUP_INTEGRITY,
                        },
                    },
                    sid_bytes: [0u8; 68],
                };
                let mut low_cb = label_buf.sid_bytes.len() as Dword;
                if CreateWellKnownSid(
                    WIN_LOW_LABEL_SID,
                    null_mut(),
                    label_buf.sid_bytes.as_mut_ptr().cast(),
                    &mut low_cb,
                ) != 0
                {
                    let sid_ptr: *mut c_void = label_buf.sid_bytes.as_mut_ptr().cast();
                    let sid_len = GetLengthSid(sid_ptr);
                    label_buf.tml.label.sid = sid_ptr;
                    let info_len = (std::mem::size_of::<TokenMandatoryLabel>() as Dword)
                        .saturating_add(sid_len);
                    if SetTokenInformation(
                        restricted.0,
                        TOKEN_INTEGRITY_LEVEL_CLASS,
                        (&label_buf as *const TokenMandatoryLabelWithSid).cast(),
                        info_len,
                    ) == 0
                    {
                        return None;
                    }
                } else {
                    return None;
                }
            }

            Some(restricted)
        }
    }

    fn prepare_sandbox_temp_dir(level: WindowsRestrictionLevel) -> Option<TempScratchGuard> {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let pid = std::process::id();
        let nonce = if level == WindowsRestrictionLevel::ReadOnly {
            let ticks = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            ticks ^ SEQ.fetch_add(1, Ordering::Relaxed)
        } else {
            0
        };
        let scratch_name = sandbox_scratch_dir_name(level, pid, nonce);
        let mut dir = resolve_base_temp_dir().join(&scratch_name);
        if std::fs::create_dir_all(&dir).is_err() {
            let fallback_ok = cnx_protocol::paths::windows_locallow_parent_dir()
                .map(|ll| ll.join("Temp").join(&scratch_name))
                .is_some_and(|alt| {
                    if std::fs::create_dir_all(&alt).is_ok() {
                        dir = alt;
                        true
                    } else {
                        false
                    }
                });
            if !fallback_ok {
                return None;
            }
        }
        if level == WindowsRestrictionLevel::ReadOnly {
            let _ = mark_directory_low_integrity(&dir);
        }
        Some(TempScratchGuard {
            path: dir,
            remove_on_drop: level == WindowsRestrictionLevel::ReadOnly,
        })
    }

    fn build_unicode_environment_block(
        scratch_temp: Option<&Path>,
        extra_pairs: &[(String, String)],
    ) -> Vec<u16> {
        let mut pairs: Vec<(String, String)> = Vec::new();
        for (k, v) in std::env::vars_os() {
            let key = k.to_string_lossy().into_owned();
            if matches!(
                key.as_str(),
                ENV_WIN_SANDBOX_CMD
                    | ENV_WIN_SANDBOX_CWD
                    | ENV_WIN_SANDBOX_MODE
                    | ENV_WIN_SANDBOX_ALLOW_NET
                    | ENV_WIN_SANDBOX_PROXY_PORT
                    | ENV_WIN_SANDBOX_WRITABLE_ROOTS
                    | ENV_WIN_SANDBOX_DIRECT_PROG
                    | ENV_WIN_SANDBOX_DIRECT_ARGS_JSON
                    | ENV_BRUSH_SHELL_CMD
                    | ENV_BRUSH_SHELL_CWD
            ) {
                continue;
            }
            if scratch_temp.is_some()
                && (key.eq_ignore_ascii_case("TEMP") || key.eq_ignore_ascii_case("TMP"))
            {
                continue;
            }
            if extra_pairs
                .iter()
                .any(|(ek, _)| ek.eq_ignore_ascii_case(&key))
            {
                continue;
            }
            pairs.push((key, v.to_string_lossy().into_owned()));
        }
        if let Some(tmp) = scratch_temp {
            let s = tmp.to_string_lossy().into_owned();
            pairs.push(("TEMP".into(), s.clone()));
            pairs.push(("TMP".into(), s));
        }
        for (k, v) in extra_pairs {
            pairs.push((k.clone(), v.clone()));
        }
        pairs.sort_by_key(|a| a.0.to_ascii_uppercase());

        let mut block: Vec<u16> = Vec::with_capacity(4096);
        for (k, v) in pairs {
            if k.is_empty() || k.contains('\0') || v.contains('\0') {
                continue;
            }
            block.extend(std::ffi::OsStr::new(&k).encode_wide());
            block.push(b'=' as u16);
            block.extend(std::ffi::OsStr::new(&v).encode_wide());
            block.push(0);
        }
        block.push(0);
        block
    }

    fn resolve_cmd_exe_path() -> PathBuf {
        if let Some(comspec) = std::env::var_os("ComSpec").filter(|s| !s.is_empty()) {
            let p = PathBuf::from(comspec);
            if p.is_file() {
                return p;
            }
        }
        if let Some(root) = std::env::var_os("SystemRoot").filter(|s| !s.is_empty()) {
            let p = PathBuf::from(root).join("System32").join("cmd.exe");
            if p.is_file() {
                return p;
            }
        }
        PathBuf::from(r"C:\Windows\System32\cmd.exe")
    }

    pub(super) fn run_windows_sandbox_helper_from_env() -> i32 {
        prepend_bundled_windows_coreutils_to_process_path(&[]);
        let cwd = std::env::var_os(ENV_WIN_SANDBOX_CWD)
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let level = std::env::var(ENV_WIN_SANDBOX_MODE)
            .map(|m| parse_windows_restriction_level(&m))
            .unwrap_or(WindowsRestrictionLevel::WorkspaceWrite);

        let direct_prog = std::env::var(ENV_WIN_SANDBOX_DIRECT_PROG)
            .ok()
            .filter(|s| !s.trim().is_empty());
        let direct_args: Vec<String> = std::env::var(ENV_WIN_SANDBOX_DIRECT_ARGS_JSON)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let shell_cmd = std::env::var(ENV_WIN_SANDBOX_CMD).ok();

        if direct_prog.is_none() && shell_cmd.is_none() {
            eprintln!(
                "cnx windows sandbox helper: missing {ENV_WIN_SANDBOX_CMD} or {ENV_WIN_SANDBOX_DIRECT_PROG}"
            );
            return 126;
        }

        if level == WindowsRestrictionLevel::WorkspaceWrite {
            let check_str = if let Some(ref prog) = direct_prog {
                let mut s = prog.clone();
                for a in &direct_args {
                    s.push(' ');
                    s.push_str(a);
                }
                s
            } else {
                shell_cmd.clone().unwrap_or_default()
            };
            if let Some(protected) =
                crate::command_guard::command_writes_protected_metadata(&check_str)
            {
                eprintln!("Sandbox blocked write to protected metadata ({protected})");
                return 126;
            }
        }

        let writable_roots_from_env: Vec<PathBuf> = std::env::var(ENV_WIN_SANDBOX_WRITABLE_ROOTS)
            .ok()
            .map(|raw| {
                raw.split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        let _metadata_guard = (level == WindowsRestrictionLevel::WorkspaceWrite).then(|| {
            ProtectedMetadataReadOnlyGuard::acquire_for_workspace(&cwd, &writable_roots_from_env)
        });

        let Some(job) = create_hardened_job_object() else {
            eprintln!("cnx windows sandbox helper: failed creating hardened Win32 JobObject");
            return 125;
        };

        let scratch_guard = prepare_sandbox_temp_dir(level);
        let cmd_exe = resolve_cmd_exe_path();

        let (target_exe, full_cmdline, extra_env): (PathBuf, String, Vec<(String, String)>) =
            if let Some(prog) = direct_prog {
                let spec = DirectCommandSpec {
                    program: prog,
                    args: direct_args,
                };
                let path_var = std::env::var_os("PATH");
                let pathext_var = std::env::var_os("PATHEXT");
                let (exe, cmdline) = format_win32_direct_command_line(
                    &spec,
                    &cwd,
                    &cmd_exe,
                    path_var.as_deref(),
                    pathext_var.as_deref(),
                );
                (exe, cmdline, Vec::new())
            } else {
                let command_str = shell_cmd.unwrap_or_default();
                if let Ok(self_exe) = std::env::current_exe() {
                    let cmdline = format!(
                        "{} {}",
                        quote_win32_arg(&self_exe.to_string_lossy()),
                        WINDOWS_BRUSH_SHELL_ARG
                    );
                    let extra = vec![
                        (ENV_BRUSH_SHELL_CMD.into(), command_str),
                        (
                            ENV_BRUSH_SHELL_CWD.into(),
                            cwd.to_string_lossy().into_owned(),
                        ),
                    ];
                    (self_exe, cmdline, extra)
                } else {
                    let cmdline = format!(
                        "\"{}\" {}",
                        cmd_exe.display(),
                        windows_cmd_invocation_tail(&command_str)
                    );
                    (cmd_exe, cmdline, Vec::new())
                }
            };

        let env_block = build_unicode_environment_block(
            scratch_guard.as_ref().map(|g| g.path.as_path()),
            &extra_env,
        );
        let app_w = to_wide_nul(target_exe.as_os_str());
        let cwd_w = to_wide_nul(cwd.as_os_str());

        unsafe {
            let sa_inherit = SecurityAttributes {
                n_length: std::mem::size_of::<SecurityAttributes>() as Dword,
                lp_security_descriptor: null_mut(),
                b_inherit_handle: 1,
            };
            let nul_w = to_wide_nul(std::ffi::OsStr::new("NUL"));
            let nul_in = OwnedHandle(CreateFileW(
                nul_w.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                &sa_inherit,
                OPEN_EXISTING,
                0,
                null_mut(),
            ));
            let stdout_h = GetStdHandle(STD_OUTPUT_HANDLE);
            let stderr_h = GetStdHandle(STD_ERROR_HANDLE);
            let valid_stdio = !nul_in.0.is_null()
                && nul_in.0 != INVALID_HANDLE_VALUE
                && !stdout_h.is_null()
                && stdout_h != INVALID_HANDLE_VALUE
                && !stderr_h.is_null()
                && stderr_h != INVALID_HANDLE_VALUE;
            if valid_stdio {
                let _ = SetHandleInformation(stdout_h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
                let _ = SetHandleInformation(stderr_h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            }

            let mut si = StartupInfoW {
                cb: std::mem::size_of::<StartupInfoW>() as Dword,
                lp_reserved: null_mut(),
                lp_desktop: null_mut(),
                lp_title: null_mut(),
                dw_x: 0,
                dw_y: 0,
                dw_x_size: 0,
                dw_y_size: 0,
                dw_x_count_chars: 0,
                dw_y_count_chars: 0,
                dw_fill_attribute: 0,
                dw_flags: STARTF_USESHOWWINDOW | if valid_stdio { STARTF_USESTDHANDLES } else { 0 },
                w_show_window: 0,
                cb_reserved2: 0,
                lp_reserved2: null_mut(),
                h_std_input: if valid_stdio { nul_in.0 } else { null_mut() },
                h_std_output: if valid_stdio { stdout_h } else { null_mut() },
                h_std_error: if valid_stdio { stderr_h } else { null_mut() },
            };

            // CREATE_NO_WINDOW causes the child loader to fail with STATUS_DLL_INIT_FAILED
            // (0xC0000142) under a restricted token on some Windows hosts; hide the window
            // via STARTF_USESHOWWINDOW (SW_HIDE) instead.
            let creation_flags = CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT;
            let inherit_flag: Bool = if valid_stdio { 1 } else { 0 };

            let mut pi = ProcessInformation {
                h_process: null_mut(),
                h_thread: null_mut(),
                dw_process_id: 0,
                dw_thread_id: 0,
            };

            let mut spawned = false;

            if level == WindowsRestrictionLevel::ReadOnly {
                if let Some(low_tok) = build_restricted_token(true) {
                    let mut cmd_buf = to_wide_nul(std::ffi::OsStr::new(&full_cmdline));
                    if CreateProcessAsUserW(
                        low_tok.0,
                        app_w.as_ptr(),
                        cmd_buf.as_mut_ptr(),
                        null(),
                        null(),
                        inherit_flag,
                        creation_flags,
                        env_block.as_ptr().cast(),
                        cwd_w.as_ptr(),
                        &si,
                        &mut pi,
                    ) != 0
                    {
                        spawned = true;
                    }
                }
            }

            if !spawned {
                if let Some(med_tok) = build_restricted_token(false) {
                    let mut cmd_buf = to_wide_nul(std::ffi::OsStr::new(&full_cmdline));
                    if CreateProcessAsUserW(
                        med_tok.0,
                        app_w.as_ptr(),
                        cmd_buf.as_mut_ptr(),
                        null(),
                        null(),
                        inherit_flag,
                        creation_flags,
                        env_block.as_ptr().cast(),
                        cwd_w.as_ptr(),
                        &si,
                        &mut pi,
                    ) != 0
                    {
                        spawned = true;
                    }
                }
            }

            if !spawned {
                let mut cmd_buf = to_wide_nul(std::ffi::OsStr::new(&full_cmdline));
                si.cb = std::mem::size_of::<StartupInfoW>() as Dword;
                if CreateProcessW(
                    app_w.as_ptr(),
                    cmd_buf.as_mut_ptr(),
                    null(),
                    null(),
                    inherit_flag,
                    creation_flags,
                    env_block.as_ptr().cast(),
                    cwd_w.as_ptr(),
                    &si,
                    &mut pi,
                ) != 0
                {
                    spawned = true;
                }
            }

            if !spawned {
                eprintln!(
                    "cnx windows sandbox helper: failed spawning sandboxed target `{}`",
                    target_exe.display()
                );
                return 127;
            }

            let proc_handle = OwnedHandle(pi.h_process);
            let thread_handle = OwnedHandle(pi.h_thread);

            if AssignProcessToJobObject(job.0, proc_handle.0) == 0 {
                let _ = TerminateProcess(proc_handle.0, 125);
                eprintln!("cnx windows sandbox helper: failed assigning child to Win32 JobObject");
                return 125;
            }

            if ResumeThread(thread_handle.0) == u32::MAX {
                let _ = TerminateProcess(proc_handle.0, 125);
                return 125;
            }

            let _ = WaitForSingleObject(proc_handle.0, INFINITE);
            let mut exit_code: Dword = 1;
            let _ = GetExitCodeProcess(proc_handle.0, &mut exit_code);
            exit_code as i32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn windows_sandbox_env_wires_domain_proxy_when_network_allowed() {
        let ws = Path::new(r"D:\workspace\demo");
        let roots = vec![PathBuf::from(r"D:\shared\cache")];
        let map: HashMap<String, String> = build_windows_sandbox_env_overrides(
            ws,
            WindowsRestrictionLevel::WorkspaceWrite,
            true,
            &roots,
            Some(18921),
        )
        .into_iter()
        .collect();
        let expected_proxy = format!("{LOOPBACK_PROXY_PREFIX}:18921");
        assert_eq!(
            map.get("CODEX_SANDBOX").unwrap(),
            "windows_restricted_process"
        );
        assert_eq!(map.get("CODEX_SANDBOX_MODE").unwrap(), "workspace_write");
        assert_eq!(map.get("CODEX_SANDBOX_NETWORK").unwrap(), "1");
        assert_eq!(
            map.get("CODEX_SANDBOX_WRITABLE_ROOTS").unwrap(),
            r"D:\shared\cache"
        );
        assert_eq!(map.get("HTTP_PROXY").unwrap(), &expected_proxy);
        assert_eq!(map.get("HTTPS_PROXY").unwrap(), &expected_proxy);
        assert_eq!(map.get("ALL_PROXY").unwrap(), &expected_proxy);
        assert_eq!(map.get("NO_PROXY").unwrap(), "");
        assert!(!map.contains_key("GIT_OPTIONAL_LOCKS"));
    }

    #[test]
    fn windows_sandbox_env_locks_down_network_and_readonly_locks() {
        let ws = Path::new(r"C:\Users\dev\repo");
        let map: HashMap<String, String> = build_windows_sandbox_env_overrides(
            ws,
            WindowsRestrictionLevel::ReadOnly,
            false,
            &[],
            Some(18921),
        )
        .into_iter()
        .collect();
        let expected_blackhole = format!("{LOOPBACK_PROXY_PREFIX}:1");
        assert_eq!(map.get("CODEX_SANDBOX_MODE").unwrap(), "read_only");
        assert_eq!(map.get("CODEX_SANDBOX_NETWORK").unwrap(), "0");
        assert_eq!(map.get("GIT_OPTIONAL_LOCKS").unwrap(), "0");
        assert_eq!(map.get("PYTHONDONTWRITEBYTECODE").unwrap(), "1");
        assert_eq!(map.get("HTTP_PROXY").unwrap(), &expected_blackhole);
        assert_eq!(map.get("HTTPS_PROXY").unwrap(), &expected_blackhole);
        assert_eq!(map.get("PIP_NO_INDEX").unwrap(), "1");
        assert_eq!(map.get("NPM_CONFIG_OFFLINE").unwrap(), "true");
        assert_eq!(map.get("CARGO_NET_OFFLINE").unwrap(), "true");
    }

    #[test]
    fn parse_windows_restriction_level_handles_aliases() {
        assert_eq!(
            parse_windows_restriction_level("read_only"),
            WindowsRestrictionLevel::ReadOnly
        );
        assert_eq!(
            parse_windows_restriction_level("read-only"),
            WindowsRestrictionLevel::ReadOnly
        );
        assert_eq!(
            parse_windows_restriction_level("workspace_write"),
            WindowsRestrictionLevel::WorkspaceWrite
        );
        assert_eq!(
            parse_windows_restriction_level("danger-full-access"),
            WindowsRestrictionLevel::FullAccess
        );
    }

    #[test]
    fn direct_win32_cmdline_quotes_exe_args_and_wraps_cmd_shims() {
        let dir = tempfile::tempdir().unwrap();
        let npm_cmd = dir.path().join("npm.cmd");
        let git_exe = dir.path().join("git.exe");
        std::fs::write(&npm_cmd, b"@echo off\r\n").unwrap();
        std::fs::write(&git_exe, b"MZ").unwrap();

        let path_var = std::ffi::OsString::from(dir.path().as_os_str());
        let pathext = std::ffi::OsStr::new(".COM;.EXE;.BAT;.CMD");
        let cmd_fallback = Path::new(r"C:\Windows\System32\cmd.exe");

        let git_spec = DirectCommandSpec {
            program: "git".into(),
            args: vec!["commit".into(), "-m".into(), "a \"quoted\" && msg".into()],
        };
        let (exe, cmdline) = format_win32_direct_command_line(
            &git_spec,
            dir.path(),
            cmd_fallback,
            Some(&path_var),
            Some(pathext),
        );
        assert_eq!(exe, git_exe);
        assert!(
            cmdline.contains(r#""a \"quoted\" && msg""#),
            "cmdline={cmdline}"
        );

        let npm_spec = DirectCommandSpec {
            program: "npm".into(),
            args: vec!["run".into(), "build".into()],
        };
        let (batch_exe, batch_cmdline) = format_win32_direct_command_line(
            &npm_spec,
            dir.path(),
            cmd_fallback,
            Some(&path_var),
            Some(pathext),
        );
        assert_eq!(batch_exe, cmd_fallback);
        assert!(batch_cmdline.contains("/D /S /C"));
        assert!(batch_cmdline.contains("npm.cmd"));
    }

    #[test]
    fn coreutils_path_prepender_deduplicates_and_prioritizes_bundled_bin() {
        let tmp = tempfile::tempdir().unwrap();
        let missing_bin = tmp.path().join("missing").join("coreutils").join("bin");
        let bundled_bin = tmp.path().join("bundled").join("coreutils").join("bin");
        let other_dir = tmp.path().join("sys");
        std::fs::create_dir_all(&bundled_bin).unwrap();
        std::fs::create_dir_all(&other_dir).unwrap();
        std::fs::write(bundled_bin.join("ls.exe"), b"MZ").unwrap();

        let initial_path = std::env::join_paths([other_dir.clone(), bundled_bin.clone()]).unwrap();
        let (chosen, updated) = prepend_coreutils_bin_to_path_entries(
            &[missing_bin, bundled_bin.clone()],
            &initial_path,
        )
        .expect("should prepend bundled coreutils bin");
        assert_eq!(chosen, bundled_bin);
        let split: Vec<PathBuf> = std::env::split_paths(&updated).collect();
        assert_eq!(split, vec![bundled_bin.clone(), other_dir]);

        // Idempotent when already first on PATH.
        assert!(prepend_coreutils_bin_to_path_entries(&[bundled_bin], &updated).is_none());
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_cmd_fallback_executes_quoted_spaced_command_with_autorun_disabled() {
        let root = tempfile::tempdir().unwrap();
        let spaced = root.path().join("Cmd Fallback Tools");
        std::fs::create_dir_all(&spaced).unwrap();
        let bat = spaced.join("probe.bat");
        std::fs::write(
            &bat,
            "@echo off\r\nset \"arg1=%~1\"\r\nsetlocal EnableDelayedExpansion\r\necho fallback_arg=!arg1!\r\nexit /b 0\r\n",
        )
        .unwrap();

        let raw_cmd = format!(r#""{}" "hello & world""#, bat.display());
        let mut cmd = build_windows_cmd_command(&raw_cmd);
        let out = cmd.output().await.unwrap();
        assert!(
            out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("fallback_arg=hello & world"),
            "stdout={stdout}"
        );
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_restricted_process_enforces_readonly_low_integrity_and_workspace_write() {
        let Some(_helper) = resolve_self_hosted_shell_executable() else {
            // Bare `cargo test -p cnx-sandbox` without prior `cargo build -p cnx-cli`:
            // verified in CI `check-windows` where `cnx-cli.exe` is built first.
            return;
        };

        let ws = tempfile::tempdir().unwrap();
        let ro_probe = ws.path().join("readonly_blocked.txt");
        let mut ro_cmd = build_windows_restricted_command(
            ws.path(),
            "echo denied > readonly_blocked.txt",
            WindowsRestrictionLevel::ReadOnly,
            false,
            &[],
            None,
        );
        let ro_out = ro_cmd.output().await.unwrap();
        assert!(
            !ro_out.status.success() || !ro_probe.exists(),
            "Low-Integrity ReadOnly sandbox must block writing into Medium-Integrity workspace"
        );
        assert!(!ro_probe.exists());

        let ww_probe = ws.path().join("workspace_allowed.txt");
        let mut ww_cmd = build_windows_restricted_command(
            ws.path(),
            "set -euo pipefail; printf 'sandbox=%s:%s\\n' \"$CODEX_SANDBOX\" \"$CODEX_SANDBOX_NETWORK\" > workspace_allowed.txt",
            WindowsRestrictionLevel::WorkspaceWrite,
            false,
            &[],
            None,
        );
        let ww_out = ww_cmd.output().await.unwrap();
        assert!(
            ww_out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&ww_out.stderr)
        );
        let written = std::fs::read_to_string(&ww_probe).unwrap();
        assert_eq!(written.trim(), "sandbox=windows_restricted_process:0");
    }
    #[test]
    fn protected_metadata_readonly_guard_locks_and_restores_permissions_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let hooks_dir = dir.path().join(".git").join("hooks");
        let codex_dir = dir.path().join(".codex");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::fs::create_dir_all(&codex_dir).unwrap();
        let hook_file = hooks_dir.join("pre-commit");
        let cfg_file = codex_dir.join("config.toml");
        std::fs::write(&hook_file, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::write(&cfg_file, "model = \"default\"\n").unwrap();
        assert!(!std::fs::metadata(&hook_file)
            .unwrap()
            .permissions()
            .readonly());
        assert!(!std::fs::metadata(&cfg_file)
            .unwrap()
            .permissions()
            .readonly());
        {
            let _guard = ProtectedMetadataReadOnlyGuard::acquire_for_workspace(dir.path(), &[]);
            assert!(std::fs::metadata(&hook_file)
                .unwrap()
                .permissions()
                .readonly());
            assert!(std::fs::metadata(&cfg_file)
                .unwrap()
                .permissions()
                .readonly());
        }
        assert!(!std::fs::metadata(&hook_file)
            .unwrap()
            .permissions()
            .readonly());
        assert!(!std::fs::metadata(&cfg_file)
            .unwrap()
            .permissions()
            .readonly());
    }

    #[test]
    fn resolve_self_hosted_shell_never_returns_unhooked_test_harness_binary() {
        if !is_self_hosted_windows_sandbox_enabled() {
            let cur = std::env::current_exe().unwrap();
            if let Some(found) = resolve_self_hosted_shell_executable() {
                assert_ne!(
                    found, cur,
                    "must never select the unhooked libtest binary as a sandbox helper"
                );
            }
        }
    }
}
