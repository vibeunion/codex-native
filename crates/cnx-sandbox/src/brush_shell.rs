//! Embedded pure-Rust Bash runtime (`brush-core`) and Direct `argv` command specification.
//!
//! Provides two execution modes across Windows, macOS, and Linux:
//! 1. **Embedded Bash (`brush-core` + `brush-builtins`)**: Gives Windows the exact same Bash/POSIX
//!    semantics (pipelines, `&&`/`||`, `set -euo pipefail`, heredocs `<< 'EOF'`, command substitution
//!    `$(...)`, parameter expansion `${VAR:-default}`, functions, loops) without bundling a 280 MB
//!    PowerShell runtime or GPLv2 BusyBox binary. Automatically registers pure-Rust `grep`/`egrep`/
//!    `fgrep` and `which` fallback builtins when those binaries are absent from `PATH` (complementing
//!    bundled `microsoft/coreutils`), and enforces `CREATE_NO_WINDOW` + `PATHEXT` (`.exe`/`.cmd`/`.bat`)
//!    resolution on Windows child processes.
//! 2. **Direct Spawn (`DirectCommandSpec`: `program` + `args`)**: Spawns external binaries (`git`,
//!    `cargo`, `python`, `node`, `npm.cmd`) directly via OS process APIs (`CreateProcessW` / `execve`)
//!    inside the active OS sandbox without any shell parsing or quoting ambiguity.

use anyhow::{bail, Result};
use brush_builtins::{BuiltinSet, ShellBuilderExt as _};
use brush_core::builtins::{
    Builtin, ContentOptions, ContentType, Invocation, ParseArgs, Registration, UsageError,
};
use brush_core::extensions::{
    DefaultErrorFormatter, DefaultTaskSpawner, ProcessLauncher, ShellExtensions,
    ShellExtensionsImpl,
};
use brush_core::openfiles::{OpenFile, OpenFiles};
use brush_core::processes::{ChildProcess, LaunchRequest};
use brush_core::{
    ExecutionContext, ExecutionExitCode, ExecutionResult, ProfileLoadBehavior, RcLoadBehavior,
    Shell, ShellFd, ShellValue, ShellVariable, SourceInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Direct non-shell process invocation (`CreateProcessW` / `execve` without shell parsing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectCommandSpec {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// Parsed execution payload from `bash` or `exec_command` tool arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellOrDirectCommand {
    Shell(String),
    Direct(DirectCommandSpec),
}

impl DirectCommandSpec {
    pub fn new(program: impl Into<String>, args: Vec<String>) -> Result<Self> {
        let prog = program.into();
        let trimmed = prog.trim();
        if trimmed.is_empty() {
            bail!("`program` must not be empty");
        }
        if trimmed.contains('\0') || args.iter().any(|a| a.contains('\0')) {
            bail!("`program` and `args` must not contain NUL bytes");
        }
        Ok(Self {
            program: trimmed.to_string(),
            args,
        })
    }

    /// Formats a deterministic, shell-quoted command representation for policy rules,
    /// `command_guard` destructive analysis, approval UI cards, and session compaction summaries.
    pub fn format_for_policy_and_display(&self) -> String {
        let mut parts = Vec::with_capacity(1 + self.args.len());
        parts.push(quote_display_token(&self.program));
        for arg in &self.args {
            parts.push(quote_display_token(arg));
        }
        parts.join(" ")
    }
}

fn quote_display_token(token: &str) -> String {
    if !token.is_empty()
        && token.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.' | '/' | ':' | '=' | '+' | '@' | ',' | '%')
        })
    {
        return token.to_string();
    }
    format!("'{}'", token.replace('\'', "'\\''"))
}

/// Parses tool JSON arguments accepting either:
/// - Direct spawn: `{"program": "git", "args": ["status", "-s"]}` or `{"argv": ["git", "status"]}`
/// - Shell command: `{"command": "cargo test 2>&1 | tail -n 20"}`
pub fn parse_shell_or_direct_arguments(arguments: &Value) -> Result<ShellOrDirectCommand> {
    if let Some(prog_val) = arguments.get("program").filter(|v| !v.is_null()) {
        let prog = prog_val
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("`program` must be a string"))?;
        let args = match arguments.get("args") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(arr)) => {
                let mut out = Vec::with_capacity(arr.len());
                for item in arr {
                    let Some(s) = item.as_str() else {
                        bail!("Every element of `args` must be a string");
                    };
                    out.push(s.to_string());
                }
                out
            }
            Some(_) => bail!("`args` must be an array of strings"),
        };
        return Ok(ShellOrDirectCommand::Direct(DirectCommandSpec::new(
            prog, args,
        )?));
    }

    if let Some(argv_val) = arguments.get("argv").filter(|v| !v.is_null()) {
        let arr = argv_val
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("`argv` must be a non-empty array of strings"))?;
        if arr.is_empty() {
            bail!("`argv` must contain at least the program name");
        }
        let mut iter = arr.iter();
        let prog = iter
            .next()
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("`argv[0]` must be a program string"))?;
        let mut args = Vec::with_capacity(arr.len().saturating_sub(1));
        for item in iter {
            let Some(s) = item.as_str() else {
                bail!("Every element of `argv` must be a string");
            };
            args.push(s.to_string());
        }
        return Ok(ShellOrDirectCommand::Direct(DirectCommandSpec::new(
            prog, args,
        )?));
    }

    if let Some(cmd) = arguments.get("command").and_then(Value::as_str) {
        if cmd.trim().is_empty() {
            bail!("`command` must not be empty");
        }
        return Ok(ShellOrDirectCommand::Shell(cmd.to_string()));
    }

    bail!("Provide either `command` (Bash script string) or `program` + `args` (Direct argv spawn)")
}

/// Extracts a normalized command string from tool arguments (`command`, `program` + `args`, or `argv`)
/// for policy evaluation, approval prefix matching, `command_guard`, and transcript compaction.
pub fn extract_command_display_string(arguments: &Value) -> Option<String> {
    if let Ok(parsed) = parse_shell_or_direct_arguments(arguments) {
        return match parsed {
            ShellOrDirectCommand::Shell(cmd) => {
                let trimmed = cmd.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }
            ShellOrDirectCommand::Direct(spec) => Some(spec.format_for_policy_and_display()),
        };
    }
    arguments
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

/// Quotes a single Win32 `CreateProcessW` argument following MSVCRT argv parsing rules.
pub fn quote_win32_arg(arg: &str) -> String {
    if !arg.is_empty()
        && !arg
            .chars()
            .any(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '"'))
    {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 4);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
            out.push('"');
            backslashes = 0;
        } else {
            out.extend(std::iter::repeat_n('\\', backslashes));
            out.push(ch);
            backslashes = 0;
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// Formats a shell command string for Windows `cmd /S /C` passed via `raw_arg`.
pub fn windows_cmd_raw_command_arg(command_str: &str) -> String {
    format!("\"{command_str}\"")
}

/// The raw command-line tail for `cmd.exe` (`/D /S /C "<command>"`).
pub fn windows_cmd_invocation_tail(command_str: &str) -> String {
    format!("/D /S /C {}", windows_cmd_raw_command_arg(command_str))
}

/// Returns `true` when `path` is a Windows batch script (`.cmd` or `.bat`).
pub fn is_windows_batch_script(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
}

fn parse_pathext_list(pathext_var: Option<&std::ffi::OsStr>) -> Vec<String> {
    let raw = pathext_var
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(".COM;.EXE;.BAT;.CMD");
    let mut out = Vec::new();
    for item in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let normalized = if item.starts_with('.') {
            item.to_ascii_lowercase()
        } else {
            format!(".{}", item.to_ascii_lowercase())
        };
        if !out.contains(&normalized) {
            out.push(normalized);
        }
    }
    if out.is_empty() {
        vec![".com".into(), ".exe".into(), ".bat".into(), ".cmd".into()]
    } else {
        out
    }
}

/// Parses a raw Win32 `REPARSE_DATA_BUFFER` payload for `IO_REPARSE_TAG_APPEXECLINK` (`0x8000001B`),
/// extracting the 3rd UTF-16 NUL-terminated string (the real MSIX package executable path).
pub fn parse_appexeclink_reparse_buffer(buf: &[u8]) -> Option<PathBuf> {
    const IO_REPARSE_TAG_APPEXECLINK: u32 = 0x8000_001B;
    if buf.len() < 16 {
        return None;
    }
    let tag = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
    if tag != IO_REPARSE_TAG_APPEXECLINK {
        return None;
    }
    let data_len = u16::from_le_bytes([buf[4], buf[5]]) as usize;
    let payload_end = (8 + data_len).min(buf.len());
    if payload_end < 12 {
        return None;
    }
    // GenericReparseBuffer starts at offset 8; first 4 bytes are AppExecLink version (u32, typically 3).
    let str_bytes = &buf[12..payload_end];
    let u16_count = str_bytes.len() / 2;
    let mut utf16 = Vec::with_capacity(u16_count);
    for chunk in str_bytes.as_chunks::<2>().0 {
        utf16.push(u16::from_le_bytes(*chunk));
    }
    // Strings: [0] PackageFamilyName, [1] AppUserModelID, [2] TargetExePath
    let mut parts = utf16.split(|&ch| ch == 0);
    let _pkg = parts.next()?;
    let _aumid = parts.next()?;
    let target_u16 = parts.next()?;
    if target_u16.is_empty() {
        return None;
    }
    let target_str = String::from_utf16_lossy(target_u16);
    let trimmed = target_str.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

#[cfg(target_os = "windows")]
pub fn resolve_windows_appexeclink_target(path: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStrExt as _;
    const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FSCTL_GET_REPARSE_POINT: u32 = 0x0009_00A8;
    const INVALID_HANDLE: isize = -1;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const core::ffi::c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: isize,
        ) -> isize;
        fn DeviceIoControl(
            h_device: isize,
            dw_io_control_code: u32,
            lp_in_buffer: *const core::ffi::c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut core::ffi::c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut core::ffi::c_void,
        ) -> i32;
        fn CloseHandle(h_object: isize) -> i32;
    }

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_ALL,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            0,
        );
        if handle == 0 || handle == INVALID_HANDLE {
            return None;
        }
        let mut buf = vec![0u8; 16 * 1024];
        let mut returned: u32 = 0;
        let ok = DeviceIoControl(
            handle,
            FSCTL_GET_REPARSE_POINT,
            std::ptr::null(),
            0,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        );
        let _ = CloseHandle(handle);
        if ok == 0 || returned == 0 {
            return None;
        }
        parse_appexeclink_reparse_buffer(&buf[..(returned as usize).min(buf.len())])
    }
}

#[cfg(not(target_os = "windows"))]
pub fn resolve_windows_appexeclink_target(_path: &Path) -> Option<PathBuf> {
    None
}

fn is_windows_launchable_file(path: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        if path.is_file() {
            return true;
        }
        std::fs::symlink_metadata(path)
            .map(|meta| !meta.file_type().is_dir())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "windows"))]
    {
        path.is_file()
    }
}

fn probe_windows_file_with_pathext(base: &Path, pathexts: &[String]) -> Option<PathBuf> {
    let has_known_ext = base
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            let dot_ext = format!(".{}", ext.to_ascii_lowercase());
            pathexts.iter().any(|pe| pe == &dot_ext)
        });
    if has_known_ext && is_windows_launchable_file(base) {
        return Some(base.to_path_buf());
    }
    for ext in pathexts {
        let mut os = base.as_os_str().to_os_string();
        os.push(ext);
        let cand = PathBuf::from(os);
        if is_windows_launchable_file(&cand) {
            return Some(cand);
        }
    }
    if is_windows_launchable_file(base) {
        return Some(base.to_path_buf());
    }
    None
}

/// Resolves a Windows executable or `.cmd`/`.bat` shim against `cwd`, `PATH`, and `PATHEXT`.
/// Pure cross-platform helper so `PATHEXT` resolution is unit-tested on all host OSes.
pub fn resolve_windows_executable_in_env(
    program: &str,
    cwd: &Path,
    path_var: Option<&std::ffi::OsStr>,
    pathext_var: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let trimmed = program.trim();
    if trimmed.is_empty() {
        return None;
    }
    let pathexts = parse_pathext_list(pathext_var);
    let has_sep = trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains(':');
    if has_sep {
        let p = Path::new(trimmed);
        let candidate = if p.is_absolute() {
            p.to_path_buf()
        } else {
            cwd.join(p)
        };
        return probe_windows_file_with_pathext(&candidate, &pathexts);
    }

    let raw_path = path_var?;
    let raw_str = raw_path.to_string_lossy();
    let sep = if cfg!(windows) || raw_str.contains(';') {
        ';'
    } else {
        ':'
    };
    for dir in raw_str.split(sep).map(str::trim).filter(|s| !s.is_empty()) {
        let base = Path::new(dir).join(trimmed);
        if let Some(hit) = probe_windows_file_with_pathext(&base, &pathexts) {
            return Some(hit);
        }
    }
    None
}

/// Custom `brush-core` `ProcessLauncher` enforcing `CREATE_NO_WINDOW` and `PATHEXT` (`.exe`/`.cmd`/`.bat`)
/// resolution on Windows while delegating to `DefaultProcessLauncher` on Unix.
#[derive(Clone, Default)]
pub struct CnxProcessLauncher;

#[cfg(not(unix))]
fn open_file_to_stdio(file: OpenFile) -> std::io::Result<std::process::Stdio> {
    use std::process::Stdio;
    match file {
        OpenFile::Stdin(_) => Ok(Stdio::inherit()),
        OpenFile::Stdout(s) => Ok(s.into()),
        OpenFile::Stderr(s) => Ok(s.into()),
        OpenFile::File(f) => Ok(f.try_clone()?.into()),
        OpenFile::PipeReader(r) => Ok(r.try_clone()?.into()),
        OpenFile::PipeWriter(w) => Ok(w.try_clone()?.into()),
        _ => Ok(Stdio::null()),
    }
}

#[cfg(not(unix))]
/// Guards a synchronously-spawned child process so `kill_on_drop` also works
/// without Tokio's Windows `RegisterWaitForSingleObject` waiter (which can fail
/// with `ERROR_ACCESS_DENIED` inside a restricted-token sandbox process).
struct StdChildWaitGuard {
    child: Option<std::process::Child>,
    kill_on_drop: bool,
}

#[cfg(not(unix))]
impl Drop for StdChildWaitGuard {
    fn drop(&mut self) {
        if self.kill_on_drop {
            if let Some(child) = self.child.as_mut() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

impl ProcessLauncher for CnxProcessLauncher {
    fn spawn(&self, request: LaunchRequest) -> Result<ChildProcess, std::io::Error> {
        #[cfg(unix)]
        {
            brush_core::extensions::DefaultProcessLauncher.spawn(request)
        }
        #[cfg(not(unix))]
        {
            use std::process::Stdio;

            let path_val = request
                .env
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
                .map(|(_, v)| std::ffi::OsString::from(v));
            let pathext_val = request
                .env
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("PATHEXT"))
                .map(|(_, v)| std::ffi::OsString::from(v));
            let prog_str = request.program.to_string_lossy();
            let resolved_raw = resolve_windows_executable_in_env(
                &prog_str,
                &request.working_dir,
                path_val.as_deref(),
                pathext_val.as_deref(),
            )
            .unwrap_or_else(|| request.program.clone());
            let is_unopened_reparse =
                !resolved_raw.is_file() && is_windows_launchable_file(&resolved_raw);
            let resolved = if is_unopened_reparse {
                resolve_windows_appexeclink_target(&resolved_raw)
                    .unwrap_or_else(|| resolved_raw.clone())
            } else {
                resolved_raw
            };
            let force_cmd_wrapper = is_windows_batch_script(&resolved)
                || (!resolved.is_file() && is_windows_launchable_file(&resolved));

            let mut std_cmd = if force_cmd_wrapper {
                let mut cmd = std::process::Command::new("cmd.exe");
                #[cfg(target_os = "windows")]
                {
                    use std::os::windows::process::CommandExt as _;
                    let mut inner_parts = Vec::with_capacity(1 + request.args.len());
                    inner_parts.push(format!("\"{}\"", resolved.display()));
                    for a in &request.args {
                        inner_parts.push(quote_win32_arg(a));
                    }
                    let inner = inner_parts.join(" ");
                    cmd.raw_arg(windows_cmd_invocation_tail(&inner));
                }
                cmd
            } else {
                let mut cmd = std::process::Command::new(&resolved);
                cmd.args(&request.args);
                cmd
            };
            // CREATE_NO_WINDOW makes the loader fail with STATUS_DLL_INIT_FAILED
            // (exit code truncated to 66) under the restricted Windows sandbox token.
            let restricted_sandbox = request.env.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("CODEX_SANDBOX") && v == "windows_restricted_process"
            });
            if !restricted_sandbox {
                cnx_protocol::process::hide_std_console_window(&mut std_cmd);
            }
            std_cmd
                .current_dir(&request.working_dir)
                .env_clear()
                .envs(request.env);

            let mut open_files = request.open_files;
            let stdin_io = match open_files.remove_fd(OpenFiles::STDIN_FD) {
                Some(f) => open_file_to_stdio(f)?,
                None => Stdio::null(),
            };
            let stdout_io = match open_files.remove_fd(OpenFiles::STDOUT_FD) {
                Some(f) => open_file_to_stdio(f)?,
                None => Stdio::null(),
            };
            let stderr_io = match open_files.remove_fd(OpenFiles::STDERR_FD) {
                Some(f) => open_file_to_stdio(f)?,
                None => Stdio::null(),
            };
            if open_files.iter_fds().next().is_some() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "custom file descriptor (>2) redirection is not supported on Windows",
                ));
            }
            std_cmd.stdin(stdin_io).stdout(stdout_io).stderr(stderr_io);

            let mut guard = StdChildWaitGuard {
                child: Some(std_cmd.spawn()?),
                kill_on_drop: request.kill_on_drop,
            };
            let exited = async move {
                loop {
                    let wait_result = guard
                        .child
                        .as_mut()
                        .expect("child guard present")
                        .try_wait();
                    match wait_result {
                        Ok(Some(status)) => {
                            drop(guard.child.take());
                            let output = std::process::Output {
                                status,
                                stdout: Vec::new(),
                                stderr: Vec::new(),
                            };
                            return Ok(ExecutionResult::from(output));
                        }
                        Ok(None) => {
                            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                        }
                        Err(err) => return Err(err),
                    }
                }
            };
            Ok(ChildProcess::from_future(exited))
        }
    }

    fn exec(&self, request: LaunchRequest) -> std::io::Error {
        #[cfg(unix)]
        {
            brush_core::extensions::DefaultProcessLauncher.exec(request)
        }
        #[cfg(not(unix))]
        {
            let _ = request;
            std::io::ErrorKind::Unsupported.into()
        }
    }
}

pub type CnxShellExtensions =
    ShellExtensionsImpl<DefaultErrorFormatter, CnxProcessLauncher, DefaultTaskSpawner>;

// ---------------------------------------------------------------------------
// Pure-Rust fallback builtins (`grep`/`egrep`/`fgrep` and `which`)
// ---------------------------------------------------------------------------

struct GrepBuiltin {
    ignore_case: bool,
    invert_match: bool,
    line_number: bool,
    count_only: bool,
    files_with_matches: bool,
    files_without_match: bool,
    quiet: bool,
    fixed_strings: bool,
    word_regexp: bool,
    only_matching: bool,
    recursive: bool,
    no_filename: bool,
    with_filename: bool,
    max_count: Option<usize>,
    before_context: usize,
    after_context: usize,
    patterns: Vec<String>,
    include_globs: Vec<String>,
    exclude_globs: Vec<String>,
    exclude_dirs: Vec<String>,
    paths: Vec<String>,
}

impl ParseArgs for GrepBuiltin {
    fn content(
        name: &str,
        _content_type: ContentType,
        _options: &ContentOptions,
    ) -> Result<String, brush_core::Error> {
        Ok(format!(
            "{name} [-ivnclLqEFworhH] [-m NUM] [-A NUM] [-B NUM] [-C NUM] [-e PATTERN] PATTERN [FILE...]\n"
        ))
    }

    fn parse(invocation: Invocation<'_>) -> Result<Self, UsageError> {
        let invoked_name = invocation.name().to_ascii_lowercase();
        let mut b = Self {
            ignore_case: false,
            invert_match: false,
            line_number: false,
            count_only: false,
            files_with_matches: false,
            files_without_match: false,
            quiet: false,
            fixed_strings: invoked_name == "fgrep",
            word_regexp: false,
            only_matching: false,
            recursive: invoked_name == "rg",
            no_filename: false,
            with_filename: false,
            max_count: None,
            before_context: 0,
            after_context: 0,
            patterns: Vec::new(),
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            exclude_dirs: vec![".git".into()],
            paths: Vec::new(),
        };

        let raw_args: Vec<String> = invocation.args().iter().map(ToString::to_string).collect();
        let mut idx = 0usize;
        let mut positional_only = false;

        while idx < raw_args.len() {
            let arg = &raw_args[idx];
            if positional_only || !arg.starts_with('-') || arg == "-" {
                if b.patterns.is_empty() {
                    b.patterns.push(arg.clone());
                } else {
                    b.paths.push(arg.clone());
                }
                idx += 1;
                continue;
            }
            if arg == "--" {
                positional_only = true;
                idx += 1;
                continue;
            }
            if arg == "--help" {
                return Err(UsageError::help(format!(
                    "Usage: {} [OPTIONS] PATTERN [FILE...]",
                    invocation.name()
                )));
            }
            if let Some(long) = arg.strip_prefix("--") {
                let (flag, inline_val) = match long.split_once('=') {
                    Some((k, v)) => (k, Some(v)),
                    None => (long, None),
                };
                match flag {
                    "ignore-case" => b.ignore_case = true,
                    "invert-match" => b.invert_match = true,
                    "line-number" => b.line_number = true,
                    "count" => b.count_only = true,
                    "files-with-matches" => b.files_with_matches = true,
                    "files-without-match" => b.files_without_match = true,
                    "quiet" | "silent" => b.quiet = true,
                    "extended-regexp" => b.fixed_strings = false,
                    "fixed-strings" => b.fixed_strings = true,
                    "word-regexp" => b.word_regexp = true,
                    "only-matching" => b.only_matching = true,
                    "recursive" | "dereference-recursive" => b.recursive = true,
                    "no-filename" => b.no_filename = true,
                    "with-filename" => b.with_filename = true,
                    "color" | "colour" | "text" | "binary-files" | "smart-case" | "hidden"
                    | "no-heading" => {}
                    "regexp" => {
                        let val = take_opt_val(&raw_args, &mut idx, inline_val, "--regexp")?;
                        b.patterns.push(val);
                    }
                    "max-count" => {
                        let val = take_opt_val(&raw_args, &mut idx, inline_val, "--max-count")?;
                        b.max_count = Some(parse_usize_arg(&val, "--max-count")?);
                    }
                    "after-context" => {
                        let val = take_opt_val(&raw_args, &mut idx, inline_val, "--after-context")?;
                        b.after_context = parse_usize_arg(&val, "--after-context")?;
                    }
                    "before-context" => {
                        let val =
                            take_opt_val(&raw_args, &mut idx, inline_val, "--before-context")?;
                        b.before_context = parse_usize_arg(&val, "--before-context")?;
                    }
                    "context" => {
                        let val = take_opt_val(&raw_args, &mut idx, inline_val, "--context")?;
                        let n = parse_usize_arg(&val, "--context")?;
                        b.before_context = n;
                        b.after_context = n;
                    }
                    "include" | "glob" => {
                        let val = take_opt_val(&raw_args, &mut idx, inline_val, flag)?;
                        if let Some(neg) = val.strip_prefix('!') {
                            b.exclude_globs.push(neg.to_string());
                        } else {
                            b.include_globs.push(val);
                        }
                    }
                    "exclude" => {
                        let val = take_opt_val(&raw_args, &mut idx, inline_val, "--exclude")?;
                        b.exclude_globs.push(val);
                    }
                    "exclude-dir" => {
                        let val = take_opt_val(&raw_args, &mut idx, inline_val, "--exclude-dir")?;
                        b.exclude_dirs.push(val);
                    }
                    _ => {
                        return Err(UsageError::new(format!(
                            "{}: unrecognized option '--{flag}'",
                            invocation.name()
                        )));
                    }
                }
                idx += 1;
                continue;
            }

            // Short cluster options (e.g. `-rnI`, `-e pat`, `-C 2` or `-C2`)
            let chars: Vec<char> = arg[1..].chars().collect();
            let mut ci = 0usize;
            while ci < chars.len() {
                let ch = chars[ci];
                match ch {
                    'i' => b.ignore_case = true,
                    'v' => b.invert_match = true,
                    'n' => b.line_number = true,
                    'c' => b.count_only = true,
                    'l' => b.files_with_matches = true,
                    'L' => b.files_without_match = true,
                    'q' | 's' => {
                        if ch == 'q' {
                            b.quiet = true;
                        }
                    }
                    'E' | 'P' => b.fixed_strings = false,
                    'F' => b.fixed_strings = true,
                    'w' => b.word_regexp = true,
                    'o' => b.only_matching = true,
                    'r' | 'R' => b.recursive = true,
                    'h' => b.no_filename = true,
                    'H' => b.with_filename = true,
                    'a' | 'I' | 'U' => {}
                    'e' | 'm' | 'A' | 'B' | 'C' | 'g' => {
                        let rest: String = chars[ci + 1..].iter().collect();
                        let val = if !rest.is_empty() {
                            rest
                        } else {
                            idx += 1;
                            raw_args.get(idx).cloned().ok_or_else(|| {
                                UsageError::new(format!("option -{ch} requires an argument"))
                            })?
                        };
                        match ch {
                            'e' => b.patterns.push(val),
                            'm' => b.max_count = Some(parse_usize_arg(&val, "-m")?),
                            'A' => b.after_context = parse_usize_arg(&val, "-A")?,
                            'B' => b.before_context = parse_usize_arg(&val, "-B")?,
                            'C' => {
                                let n = parse_usize_arg(&val, "-C")?;
                                b.before_context = n;
                                b.after_context = n;
                            }
                            'g' => {
                                if let Some(neg) = val.strip_prefix('!') {
                                    b.exclude_globs.push(neg.to_string());
                                } else {
                                    b.include_globs.push(val);
                                }
                            }
                            _ => {}
                        }
                        break;
                    }
                    _ if ch.is_ascii_digit() => {
                        let digits: String = chars[ci..]
                            .iter()
                            .take_while(|c| c.is_ascii_digit())
                            .collect();
                        let n = parse_usize_arg(&digits, "-NUM")?;
                        b.before_context = n;
                        b.after_context = n;
                        ci += digits.len();
                        continue;
                    }
                    _ => {
                        return Err(UsageError::new(format!(
                            "{}: invalid option -- '{ch}'",
                            invocation.name()
                        )));
                    }
                }
                ci += 1;
            }
            idx += 1;
        }

        if b.patterns.is_empty() {
            return Err(UsageError::new(format!(
                "{}: missing search pattern",
                invocation.name()
            )));
        }
        Ok(b)
    }
}

fn take_opt_val(
    args: &[String],
    idx: &mut usize,
    inline: Option<&str>,
    opt: &str,
) -> Result<String, UsageError> {
    if let Some(v) = inline {
        return Ok(v.to_string());
    }
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| UsageError::new(format!("option '{opt}' requires an argument")))
}

fn parse_usize_arg(raw: &str, opt: &str) -> Result<usize, UsageError> {
    raw.trim()
        .parse::<usize>()
        .map_err(|_| UsageError::new(format!("invalid numeric argument for {opt}: '{raw}'")))
}

fn wildcard_match(pattern: &str, name: &str) -> bool {
    let mut rx = String::from("^");
    for ch in pattern.chars() {
        match ch {
            '*' => rx.push_str(".*"),
            '?' => rx.push('.'),
            _ => rx.push_str(&regex::escape(&ch.to_string())),
        }
    }
    rx.push('$');
    regex::RegexBuilder::new(&rx)
        .case_insensitive(cfg!(windows))
        .build()
        .is_ok_and(|re| re.is_match(name))
}

impl GrepBuiltin {
    fn build_regex(&self) -> Result<regex::Regex, String> {
        let alts: Vec<String> = self
            .patterns
            .iter()
            .map(|p| {
                let core = if self.fixed_strings {
                    regex::escape(p)
                } else {
                    p.clone()
                };
                if self.word_regexp {
                    format!(r"\b(?:{core})\b")
                } else {
                    format!("(?:{core})")
                }
            })
            .collect();
        let combined = alts.join("|");
        regex::RegexBuilder::new(&combined)
            .case_insensitive(self.ignore_case)
            .build()
            .map_err(|e| format!("invalid regex: {e}"))
    }

    fn file_passes_globs(&self, file_name: &str) -> bool {
        if self
            .exclude_globs
            .iter()
            .any(|g| wildcard_match(g, file_name))
        {
            return false;
        }
        if self.include_globs.is_empty() {
            return true;
        }
        self.include_globs
            .iter()
            .any(|g| wildcard_match(g, file_name))
    }

    fn collect_targets(
        &self,
        cwd: &Path,
        stderr: &mut dyn Write,
    ) -> (Vec<(String, PathBuf)>, bool) {
        let mut out = Vec::new();
        let mut had_err = false;
        let roots: Vec<String> = if self.paths.is_empty() && self.recursive {
            vec![".".to_string()]
        } else {
            self.paths.clone()
        };

        for raw in roots {
            let abs = if Path::new(&raw).is_absolute() {
                PathBuf::from(&raw)
            } else {
                cwd.join(&raw)
            };
            if abs.is_dir() {
                if !self.recursive {
                    let _ = writeln!(stderr, "grep: {raw}: Is a directory");
                    had_err = true;
                    continue;
                }
                self.walk_dir(&abs, &raw, &mut out);
            } else if abs.exists() {
                out.push((raw, abs));
            } else {
                let _ = writeln!(stderr, "grep: {raw}: No such file or directory");
                had_err = true;
            }
        }
        (out, had_err)
    }

    fn walk_dir(&self, abs_dir: &Path, display_prefix: &str, out: &mut Vec<(String, PathBuf)>) {
        let Ok(rd) = std::fs::read_dir(abs_dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let disp = if display_prefix == "." {
                name.clone()
            } else {
                format!("{}/{}", display_prefix.trim_end_matches(['/', '\\']), name)
            };
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                if self.exclude_dirs.iter().any(|d| d == &name) {
                    continue;
                }
                self.walk_dir(&path, &disp, out);
            } else if ft.is_file() && self.file_passes_globs(&name) {
                out.push((disp, path));
            }
        }
    }

    fn search_reader(
        &self,
        re: &regex::Regex,
        label: Option<&str>,
        reader: impl Read,
        stdout: &mut dyn Write,
    ) -> std::io::Result<usize> {
        let buf = BufReader::new(reader);
        let mut lines: Vec<String> = Vec::new();
        for line_res in buf.lines() {
            match line_res {
                Ok(l) => lines.push(l),
                Err(_) => break, // Stop cleanly on binary / non-UTF8 stream
            }
        }

        let mut matched_indices = Vec::new();
        for (idx, line) in lines.iter().enumerate() {
            let is_hit = re.is_match(line);
            let keep = if self.invert_match { !is_hit } else { is_hit };
            if keep {
                matched_indices.push(idx);
                if let Some(max) = self.max_count {
                    if matched_indices.len() >= max {
                        break;
                    }
                }
            }
        }

        let count = matched_indices.len();
        if self.quiet {
            return Ok(count);
        }
        if self.files_with_matches {
            if count > 0 {
                if let Some(lbl) = label {
                    writeln!(stdout, "{lbl}")?;
                } else {
                    writeln!(stdout, "(standard input)")?;
                }
            }
            return Ok(count);
        }
        if self.files_without_match {
            if count == 0 {
                if let Some(lbl) = label {
                    writeln!(stdout, "{lbl}")?;
                } else {
                    writeln!(stdout, "(standard input)")?;
                }
            }
            return Ok(count);
        }
        if self.count_only {
            if let Some(lbl) = label {
                writeln!(stdout, "{lbl}:{count}")?;
            } else {
                writeln!(stdout, "{count}")?;
            }
            return Ok(count);
        }

        if self.only_matching && !self.invert_match {
            for &idx in &matched_indices {
                for m in re.find_iter(&lines[idx]) {
                    if let Some(lbl) = label {
                        write!(stdout, "{lbl}:")?;
                    }
                    if self.line_number {
                        write!(stdout, "{}:", idx + 1)?;
                    }
                    writeln!(stdout, "{}", m.as_str())?;
                }
            }
            return Ok(count);
        }

        if self.before_context == 0 && self.after_context == 0 {
            for &idx in &matched_indices {
                if let Some(lbl) = label {
                    write!(stdout, "{lbl}:")?;
                }
                if self.line_number {
                    write!(stdout, "{}:", idx + 1)?;
                }
                writeln!(stdout, "{}", lines[idx])?;
            }
            return Ok(count);
        }

        let mut emit_mask = vec![false; lines.len()];
        let mut is_match_line = vec![false; lines.len()];
        for &idx in &matched_indices {
            is_match_line[idx] = true;
            let start = idx.saturating_sub(self.before_context);
            let end = (idx + self.after_context + 1).min(lines.len());
            for flag in &mut emit_mask[start..end] {
                *flag = true;
            }
        }
        let mut prev_emitted: Option<usize> = None;
        for (idx, &emit) in emit_mask.iter().enumerate() {
            if !emit {
                continue;
            }
            if let Some(prev) = prev_emitted {
                if idx > prev + 1 {
                    writeln!(stdout, "--")?;
                }
            }
            let sep = if is_match_line[idx] { ':' } else { '-' };
            if let Some(lbl) = label {
                write!(stdout, "{lbl}{sep}")?;
            }
            if self.line_number {
                write!(stdout, "{}{sep}", idx + 1)?;
            }
            writeln!(stdout, "{}", lines[idx])?;
            prev_emitted = Some(idx);
        }

        Ok(count)
    }
}

impl<SE: ShellExtensions> Builtin<SE> for GrepBuiltin {
    type Error = brush_core::Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn execute(
        self,
        context: ExecutionContext<'_, SE>,
    ) -> Result<ExecutionResult, Self::Error> {
        let mut stdout = context.stdout();
        let mut stderr = context.stderr();

        let re = match self.build_regex() {
            Ok(r) => r,
            Err(msg) => {
                let _ = writeln!(stderr, "grep: {msg}");
                return Ok(ExecutionExitCode::InvalidUsage.into());
            }
        };

        if self.paths.is_empty() && !self.recursive {
            let show_lbl = self.with_filename && !self.no_filename;
            let count = self.search_reader(
                &re,
                show_lbl.then_some("(standard input)"),
                context.stdin(),
                &mut stdout,
            )?;
            return Ok(if count > 0 {
                ExecutionResult::success()
            } else {
                ExecutionResult::general_error()
            });
        }

        let cwd = context.shell.working_dir().to_path_buf();
        let (targets, had_err) = self.collect_targets(&cwd, &mut stderr);
        let multi = targets.len() > 1 || self.recursive;
        let show_filename = !self.no_filename && (self.with_filename || multi);

        let mut total_matches = 0usize;
        for (disp, abs_path) in targets {
            if disp == "-" {
                let count = self.search_reader(
                    &re,
                    show_filename.then_some("(standard input)"),
                    context.stdin(),
                    &mut stdout,
                )?;
                total_matches += count;
            } else {
                match std::fs::File::open(&abs_path) {
                    Ok(file) => {
                        let count = self.search_reader(
                            &re,
                            show_filename.then_some(disp.as_str()),
                            file,
                            &mut stdout,
                        )?;
                        total_matches += count;
                        if self.quiet && total_matches > 0 {
                            return Ok(ExecutionResult::success());
                        }
                    }
                    Err(err) => {
                        let _ = writeln!(stderr, "grep: {disp}: {err}");
                        return Ok(ExecutionExitCode::InvalidUsage.into());
                    }
                }
            }
        }

        if had_err && !self.quiet {
            return Ok(ExecutionExitCode::InvalidUsage.into());
        }
        Ok(if total_matches > 0 {
            ExecutionResult::success()
        } else {
            ExecutionResult::general_error()
        })
    }
}

struct WhichBuiltin {
    all: bool,
    silent: bool,
    names: Vec<String>,
}

impl ParseArgs for WhichBuiltin {
    fn content(
        name: &str,
        _content_type: ContentType,
        _options: &ContentOptions,
    ) -> Result<String, brush_core::Error> {
        Ok(format!("{name} [-as] COMMAND...\n"))
    }

    fn parse(invocation: Invocation<'_>) -> Result<Self, UsageError> {
        let mut all = false;
        let mut silent = false;
        let mut names = Vec::new();
        let mut positional = false;
        for raw in invocation.args() {
            let arg = raw.to_string();
            if !positional && arg == "--" {
                positional = true;
                continue;
            }
            if !positional && arg.starts_with('-') && arg.len() > 1 {
                for ch in arg[1..].chars() {
                    match ch {
                        'a' => all = true,
                        's' => silent = true,
                        _ => {
                            return Err(UsageError::new(format!(
                                "{}: invalid option -- '{ch}'",
                                invocation.name()
                            )));
                        }
                    }
                }
                continue;
            }
            names.push(arg);
        }
        if names.is_empty() {
            return Err(UsageError::new("which: missing command operand"));
        }
        Ok(Self { all, silent, names })
    }
}

impl<SE: ShellExtensions> Builtin<SE> for WhichBuiltin {
    type Error = brush_core::Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn execute(
        self,
        context: ExecutionContext<'_, SE>,
    ) -> Result<ExecutionResult, Self::Error> {
        let mut stdout = context.stdout();
        let mut all_found = true;
        for name in &self.names {
            let mut found_any = false;
            for hit in context.shell.find_executables_in_path(name) {
                found_any = true;
                if !self.silent {
                    writeln!(stdout, "{}", hit.display())?;
                }
                if !self.all {
                    break;
                }
            }
            if !found_any {
                all_found = false;
            }
        }
        Ok(if all_found {
            ExecutionResult::success()
        } else {
            ExecutionResult::general_error()
        })
    }
}

struct CatBuiltin {
    number_lines: bool,
    paths: Vec<String>,
}

impl ParseArgs for CatBuiltin {
    fn content(
        name: &str,
        _content_type: ContentType,
        _options: &ContentOptions,
    ) -> Result<String, brush_core::Error> {
        Ok(format!("{name} [-nu] [FILE...]\n"))
    }

    fn parse(invocation: Invocation<'_>) -> Result<Self, UsageError> {
        let mut number_lines = false;
        let mut paths = Vec::new();
        let mut positional = false;
        for raw in invocation.args() {
            let arg = raw.to_string();
            if !positional && arg == "--" {
                positional = true;
                continue;
            }
            if !positional && arg.starts_with('-') && arg.len() > 1 {
                for ch in arg[1..].chars() {
                    match ch {
                        'n' => number_lines = true,
                        'u' => {}
                        _ => {
                            return Err(UsageError::new(format!(
                                "{}: invalid option -- '{ch}'",
                                invocation.name()
                            )));
                        }
                    }
                }
                continue;
            }
            paths.push(arg);
        }
        Ok(Self {
            number_lines,
            paths,
        })
    }
}

impl CatBuiltin {
    fn copy_stream(
        &self,
        mut reader: impl Read,
        stdout: &mut dyn Write,
        line_no: &mut usize,
    ) -> std::io::Result<()> {
        if !self.number_lines {
            std::io::copy(&mut reader, stdout)?;
            return Ok(());
        }
        let mut buf = BufReader::new(reader);
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = buf.read_until(b'\n', &mut line)?;
            if n == 0 {
                break;
            }
            *line_no += 1;
            write!(stdout, "{:6}\t", *line_no)?;
            stdout.write_all(&line)?;
        }
        Ok(())
    }
}

impl<SE: ShellExtensions> Builtin<SE> for CatBuiltin {
    type Error = brush_core::Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn execute(
        self,
        context: ExecutionContext<'_, SE>,
    ) -> Result<ExecutionResult, Self::Error> {
        let mut stdout = context.stdout();
        let mut stderr = context.stderr();
        let mut line_no = 0usize;
        if self.paths.is_empty() {
            self.copy_stream(context.stdin(), &mut stdout, &mut line_no)?;
            let _ = stdout.flush();
            return Ok(ExecutionResult::success());
        }
        let cwd = context.shell.working_dir().to_path_buf();
        let mut had_err = false;
        for raw in &self.paths {
            if raw == "-" {
                self.copy_stream(context.stdin(), &mut stdout, &mut line_no)?;
                continue;
            }
            let path = if Path::new(raw).is_absolute() {
                PathBuf::from(raw)
            } else {
                cwd.join(raw)
            };
            match std::fs::File::open(&path) {
                Ok(file) => {
                    self.copy_stream(file, &mut stdout, &mut line_no)?;
                }
                Err(err) => {
                    let _ = writeln!(stderr, "cat: {raw}: {err}");
                    had_err = true;
                }
            }
        }
        let _ = stdout.flush();
        Ok(if had_err {
            ExecutionResult::general_error()
        } else {
            ExecutionResult::success()
        })
    }
}

struct MissingGitBuiltin;

impl ParseArgs for MissingGitBuiltin {
    fn content(
        name: &str,
        _content_type: ContentType,
        _options: &ContentOptions,
    ) -> Result<String, brush_core::Error> {
        Ok(format!(
            "{name} [ARGS...]
"
        ))
    }

    fn parse(_invocation: Invocation<'_>) -> Result<Self, UsageError> {
        Ok(Self)
    }
}

impl<SE: ShellExtensions> Builtin<SE> for MissingGitBuiltin {
    type Error = brush_core::Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn execute(
        self,
        context: ExecutionContext<'_, SE>,
    ) -> Result<ExecutionResult, Self::Error> {
        let mut stderr = context.stderr();
        let _ = writeln!(
            stderr,
            "git: 当前系统未检测到 Git（git.exe 未安装或不在 PATH 中）。
             安装指引：在终端执行 `winget install --id Git.Git -e`，或前往 https://git-scm.com/download/win 下载安装后重启应用。
             Agent hint: Host has no Git binary installed (`host_git_not_installed`). Do NOT retry `git` CLI commands; inspect and edit files directly."
        );
        let _ = stderr.flush();
        Ok(ExecutionResult::new(127))
    }
}

#[cfg(target_os = "windows")]
struct WindowsAppAliasBuiltin {
    invoked_name: String,
    args: Vec<String>,
}

#[cfg(target_os = "windows")]
impl ParseArgs for WindowsAppAliasBuiltin {
    fn content(
        name: &str,
        _content_type: ContentType,
        _options: &ContentOptions,
    ) -> Result<String, brush_core::Error> {
        Ok(format!(
            "{name} [ARGS...]
"
        ))
    }

    fn parse(invocation: Invocation<'_>) -> Result<Self, UsageError> {
        Ok(Self {
            invoked_name: invocation.name().to_string(),
            args: invocation.args().iter().map(ToString::to_string).collect(),
        })
    }
}

#[cfg(target_os = "windows")]
impl<SE: ShellExtensions> Builtin<SE> for WindowsAppAliasBuiltin {
    type Error = brush_core::Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn execute(
        self,
        context: ExecutionContext<'_, SE>,
    ) -> Result<ExecutionResult, Self::Error> {
        use std::os::windows::process::CommandExt as _;
        let cwd = context.shell.working_dir().to_path_buf();
        let path_os = context
            .shell
            .env_str("PATH")
            .map(|v| std::ffi::OsString::from(v.as_ref()))
            .or_else(|| std::env::var_os("PATH"));
        let pathext_os = context
            .shell
            .env_str("PATHEXT")
            .map(|v| std::ffi::OsString::from(v.as_ref()))
            .or_else(|| std::env::var_os("PATHEXT"));
        let Some(shim_path) = resolve_windows_executable_in_env(
            &self.invoked_name,
            &cwd,
            path_os.as_deref(),
            pathext_os.as_deref(),
        ) else {
            let mut stderr = context.stderr();
            let _ = writeln!(stderr, "{}: command not found", self.invoked_name);
            return Ok(ExecutionResult::new(127));
        };
        let target = resolve_windows_appexeclink_target(&shim_path).unwrap_or(shim_path);
        let mut cmd = if target.is_file() {
            let mut c = std::process::Command::new(&target);
            c.args(&self.args);
            c
        } else {
            let mut c = std::process::Command::new("cmd.exe");
            let mut parts = Vec::with_capacity(1 + self.args.len());
            parts.push(format!("\"{}\"", target.display()));
            for a in &self.args {
                parts.push(quote_win32_arg(a));
            }
            c.raw_arg(windows_cmd_invocation_tail(&parts.join(" ")));
            c
        };
        cnx_protocol::process::hide_std_console_window(&mut cmd);
        cmd.current_dir(&cwd);
        for (key, _) in context.shell.env().iter_exported() {
            if let Some(val) = context.shell.env_str(key) {
                cmd.env(key, val.as_ref());
            }
        }
        match cmd.output() {
            Ok(out) => {
                let _ = context.stdout().write_all(&out.stdout);
                let _ = context.stdout().flush();
                let _ = context.stderr().write_all(&out.stderr);
                let _ = context.stderr().flush();
                let code = out.status.code().unwrap_or(1).clamp(0, 255) as u8;
                Ok(ExecutionResult::new(code))
            }
            Err(err) => {
                let mut stderr = context.stderr();
                let _ = writeln!(stderr, "{}: {err}", self.invoked_name);
                Ok(ExecutionResult::new(126))
            }
        }
    }
}

struct CpEfsBuiltin {
    recursive: bool,
    no_clobber: bool,
    positional: Vec<String>,
}

impl ParseArgs for CpEfsBuiltin {
    fn content(
        name: &str,
        _content_type: ContentType,
        _options: &ContentOptions,
    ) -> Result<String, brush_core::Error> {
        Ok(format!(
            "{name} [-rRafpvn] SOURCE... DEST
"
        ))
    }

    fn parse(invocation: Invocation<'_>) -> Result<Self, UsageError> {
        let mut recursive = false;
        let mut no_clobber = false;
        let mut positional = Vec::new();
        let mut after_dd = false;
        for raw in invocation.args() {
            let arg = raw.to_string();
            if !after_dd && arg == "--" {
                after_dd = true;
                continue;
            }
            if !after_dd && arg.starts_with("--") {
                match arg.as_str() {
                    "--recursive" | "--archive" => recursive = true,
                    "--no-clobber" => no_clobber = true,
                    "--force" | "--preserve" | "--verbose" | "--dereference" => {}
                    "--version" => {
                        return Err(UsageError::help(format!(
                            "cp (codex-native EFS-safe builtin) {}",
                            env!("CARGO_PKG_VERSION")
                        )));
                    }
                    "--help" => {
                        return Err(UsageError::help(
                            "Usage: cp [-rRafpn] SOURCE... DEST".to_string(),
                        ));
                    }
                    _ => {}
                }
                continue;
            }
            if !after_dd && arg.starts_with('-') && arg.len() > 1 {
                for ch in arg[1..].chars() {
                    match ch {
                        'r' | 'R' | 'a' => recursive = true,
                        'n' => no_clobber = true,
                        'f' | 'p' | 'v' | 'L' | 'P' | 'H' | 'u' => {}
                        _ => {}
                    }
                }
                continue;
            }
            positional.push(arg);
        }
        if positional.len() < 2 {
            return Err(UsageError::new("cp: missing file operand"));
        }
        Ok(Self {
            recursive,
            no_clobber,
            positional,
        })
    }
}

pub fn copy_path_stream_stripping_efs(
    src: &Path,
    dst: &Path,
    recursive: bool,
    no_clobber: bool,
) -> std::io::Result<()> {
    if src.is_dir() {
        if !recursive {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("omitting directory '{}'", src.display()),
            ));
        }
        std::fs::create_dir_all(dst)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            let child_src = entry.path();
            let child_dst = dst.join(entry.file_name());
            copy_path_stream_stripping_efs(&child_src, &child_dst, true, no_clobber)?;
        }
        return Ok(());
    }
    if no_clobber && dst.exists() {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    // Stream content bytes instead of `std::fs::copy` (`CopyFileW`), avoiding Win32
    // `ERROR_ENCRYPTION_FAILED` (os error 6000) when copying EFS-encrypted MSIX assets.
    let mut reader = std::fs::File::open(src)?;
    let mut writer = std::fs::File::create(dst)?;
    std::io::copy(&mut reader, &mut writer)?;
    writer.flush()?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn path_or_children_efs_encrypted(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    const FILE_ATTRIBUTE_ENCRYPTED: u32 = 0x0000_4000;
    if let Ok(meta) = std::fs::metadata(path) {
        if (meta.file_attributes() & FILE_ATTRIBUTE_ENCRYPTED) != 0 {
            return true;
        }
        if meta.is_dir() {
            if let Ok(rd) = std::fs::read_dir(path) {
                for entry in rd.flatten().take(32) {
                    if path_or_children_efs_encrypted(&entry.path()) {
                        return true;
                    }
                }
            }
        }
    }
    let lower = path.to_string_lossy().to_ascii_lowercase();
    lower.contains("\\windowsapps\\") || lower.contains("/windowsapps/")
}

#[cfg(not(target_os = "windows"))]
fn path_or_children_efs_encrypted(_path: &Path) -> bool {
    false
}

impl<SE: ShellExtensions> Builtin<SE> for CpEfsBuiltin {
    type Error = brush_core::Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn execute(
        self,
        context: ExecutionContext<'_, SE>,
    ) -> Result<ExecutionResult, Self::Error> {
        let cwd = context.shell.working_dir().to_path_buf();
        let resolve = |raw: &str| -> PathBuf {
            let p = Path::new(raw);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                cwd.join(p)
            }
        };
        let (dest_raw, sources_raw) = self
            .positional
            .split_last()
            .expect("cp requires >= 2 operands");
        let dest = resolve(dest_raw);
        let dest_is_dir = dest.is_dir() || sources_raw.len() > 1;
        let mut stderr = context.stderr();
        if sources_raw.len() > 1 && !dest.is_dir() {
            let _ = writeln!(stderr, "cp: target '{dest_raw}' is not a directory");
            return Ok(ExecutionResult::general_error());
        }
        let mut had_err = false;
        for s_raw in sources_raw {
            let src = resolve(s_raw);
            let target = if dest_is_dir {
                let Some(fname) = src.file_name() else {
                    let _ = writeln!(stderr, "cp: invalid source '{s_raw}'");
                    had_err = true;
                    continue;
                };
                dest.join(fname)
            } else {
                dest.clone()
            };
            let try_res = if path_or_children_efs_encrypted(&src) || src.is_dir() {
                copy_path_stream_stripping_efs(&src, &target, self.recursive, self.no_clobber)
            } else if self.no_clobber && target.exists() {
                Ok(())
            } else {
                std::fs::copy(&src, &target).map(|_| ()).or_else(|err| {
                    if err.raw_os_error() == Some(6000) {
                        copy_path_stream_stripping_efs(
                            &src,
                            &target,
                            self.recursive,
                            self.no_clobber,
                        )
                    } else {
                        Err(err)
                    }
                })
            };
            if let Err(err) = try_res {
                let _ = writeln!(
                    stderr,
                    "cp: cannot copy '{s_raw}' to '{}': {err}",
                    target.display()
                );
                had_err = true;
            }
        }
        Ok(if had_err {
            ExecutionResult::general_error()
        } else {
            ExecutionResult::success()
        })
    }
}

#[derive(Clone, Default)]
struct FallbackBuiltinConfig {
    force_fallback_builtins: bool,
}

#[derive(Debug, Clone)]
enum SubshellTarget {
    CommandString {
        cmd: String,
        arg0: Option<String>,
        args: Vec<String>,
    },
    ScriptFile {
        script: String,
        args: Vec<String>,
    },
    Stdin {
        args: Vec<String>,
    },
}

struct SubshellBuiltin {
    invoked_name: String,
    errexit: bool,
    nounset: bool,
    xtrace: bool,
    verbose: bool,
    noglob: bool,
    noexec: bool,
    pipefail: bool,
    posix: bool,
    target: SubshellTarget,
}

impl ParseArgs for SubshellBuiltin {
    fn content(
        name: &str,
        _content_type: ContentType,
        _options: &ContentOptions,
    ) -> Result<String, brush_core::Error> {
        Ok(format!(
            "{name} [-euxvfnls] [-o OPTION] [-c COMMAND [ARG0 [ARGS...]] | SCRIPT [ARGS...]]\n"
        ))
    }

    fn parse(invocation: Invocation<'_>) -> Result<Self, UsageError> {
        let invoked_name = invocation.name().to_string();
        let raw_args: Vec<String> = invocation.args().iter().map(ToString::to_string).collect();
        let mut errexit = false;
        let mut nounset = false;
        let mut xtrace = false;
        let mut verbose = false;
        let mut noglob = false;
        let mut noexec = false;
        let mut pipefail = false;
        let mut posix = invoked_name == "sh";
        let mut dash_c = false;
        let mut dash_s = false;
        let mut inline_cmd: Option<String> = None;

        let apply_named_opt = |opt: &str,
                               enable: bool,
                               errexit: &mut bool,
                               nounset: &mut bool,
                               xtrace: &mut bool,
                               verbose: &mut bool,
                               noglob: &mut bool,
                               noexec: &mut bool,
                               pipefail: &mut bool,
                               posix: &mut bool|
         -> Result<(), UsageError> {
            match opt {
                "errexit" => *errexit = enable,
                "nounset" => *nounset = enable,
                "xtrace" => *xtrace = enable,
                "verbose" => *verbose = enable,
                "noglob" => *noglob = enable,
                "noexec" => *noexec = enable,
                "pipefail" => *pipefail = enable,
                "posix" => *posix = enable,
                _ => {
                    return Err(UsageError::new(format!(
                        "{invoked_name}: invalid option name '{opt}'"
                    )));
                }
            }
            Ok(())
        };

        let mut idx = 0usize;
        while idx < raw_args.len() {
            let arg = &raw_args[idx];
            if arg == "--" {
                idx += 1;
                break;
            }
            if arg == "-" || (!arg.starts_with('-') && !arg.starts_with('+')) {
                break;
            }
            if let Some(long) = arg.strip_prefix("--") {
                match long {
                    "norc" | "noprofile" | "login" | "noediting" => {}
                    "posix" => posix = true,
                    "verbose" => verbose = true,
                    "help" => {
                        return Err(UsageError::help(format!(
                            "Usage: {invoked_name} [OPTIONS] [-c COMMAND | SCRIPT] [ARGS...]"
                        )));
                    }
                    _ => {
                        return Err(UsageError::new(format!(
                            "{invoked_name}: unrecognized option '--{long}'"
                        )));
                    }
                }
                idx += 1;
                continue;
            }

            let enable = arg.starts_with('-');
            let chars: Vec<char> = arg[1..].chars().collect();
            let mut ci = 0usize;
            let mut stop_opts = false;
            while ci < chars.len() {
                let ch = chars[ci];
                match ch {
                    'e' => errexit = enable,
                    'u' => nounset = enable,
                    'x' => xtrace = enable,
                    'v' => verbose = enable,
                    'f' => noglob = enable,
                    'n' => noexec = enable,
                    'l' | 'i' => {}
                    's' if enable => dash_s = true,
                    'c' if enable => {
                        dash_c = true;
                        let rest: String = chars[ci + 1..].iter().collect();
                        if !rest.is_empty() {
                            inline_cmd = Some(rest);
                        }
                        idx += 1;
                        stop_opts = true;
                        break;
                    }
                    'o' => {
                        let rest: String = chars[ci + 1..].iter().collect();
                        let opt_name = if !rest.is_empty() {
                            rest
                        } else {
                            idx += 1;
                            raw_args.get(idx).cloned().ok_or_else(|| {
                                UsageError::new(format!(
                                    "{invoked_name}: {}o: option requires an argument",
                                    if enable { '-' } else { '+' }
                                ))
                            })?
                        };
                        apply_named_opt(
                            &opt_name,
                            enable,
                            &mut errexit,
                            &mut nounset,
                            &mut xtrace,
                            &mut verbose,
                            &mut noglob,
                            &mut noexec,
                            &mut pipefail,
                            &mut posix,
                        )?;
                        break;
                    }
                    _ => {
                        return Err(UsageError::new(format!(
                            "{invoked_name}: {}{ch}: invalid option",
                            if enable { '-' } else { '+' }
                        )));
                    }
                }
                ci += 1;
            }
            if stop_opts {
                break;
            }
            idx += 1;
        }

        let remaining = &raw_args[idx..];
        let target = if dash_c {
            let (cmd, rest) = if let Some(cmd) = inline_cmd {
                (cmd, remaining)
            } else {
                let Some((first, tail)) = remaining.split_first() else {
                    return Err(UsageError::new(format!(
                        "{invoked_name}: -c: option requires an argument"
                    )));
                };
                (first.clone(), tail)
            };
            let (arg0, args) = match rest.split_first() {
                Some((a0, tail)) => (Some(a0.clone()), tail.to_vec()),
                None => (None, Vec::new()),
            };
            SubshellTarget::CommandString { cmd, arg0, args }
        } else if dash_s || remaining.is_empty() {
            SubshellTarget::Stdin {
                args: remaining.to_vec(),
            }
        } else {
            SubshellTarget::ScriptFile {
                script: remaining[0].clone(),
                args: remaining[1..].to_vec(),
            }
        };

        Ok(Self {
            invoked_name,
            errexit,
            nounset,
            xtrace,
            verbose,
            noglob,
            noexec,
            pipefail,
            posix,
            target,
        })
    }
}

async fn execute_subshell_builtin(
    builtin: SubshellBuiltin,
    cwd: PathBuf,
    mut fds: HashMap<ShellFd, OpenFile>,
    inherited_env: HashMap<String, String>,
    force_fallback_builtins: bool,
) -> Result<ExecutionResult, brush_core::Error> {
    let (shell_name, shell_args) = match &builtin.target {
        SubshellTarget::CommandString { arg0, args, .. } => (
            arg0.clone().unwrap_or_else(|| builtin.invoked_name.clone()),
            args.clone(),
        ),
        SubshellTarget::ScriptFile { script, .. } => (script.clone(), Vec::new()),
        SubshellTarget::Stdin { args } => (builtin.invoked_name.clone(), args.clone()),
    };

    let stdin_script = if matches!(builtin.target, SubshellTarget::Stdin { .. }) {
        let mut buf = Vec::new();
        if let Some(mut stdin_file) = fds.remove(&OpenFiles::STDIN_FD) {
            let _ = stdin_file.read_to_end(&mut buf);
        }
        Some(String::from_utf8_lossy(&buf).into_owned())
    } else {
        None
    };

    let mut stderr_fallback = fds.get(&OpenFiles::STDERR_FD).cloned();
    let mut shell = match create_embedded_brush_shell_internal(
        &cwd,
        Some(fds),
        Some(&inherited_env),
        force_fallback_builtins,
        Some(shell_name),
        Some(shell_args),
    )
    .await
    {
        Ok(s) => s,
        Err(err) => {
            if let Some(err_out) = stderr_fallback.as_mut() {
                let _ = writeln!(err_out, "{}: {err:#}", builtin.invoked_name);
            }
            return Ok(ExecutionResult::new(125));
        }
    };

    {
        let opts = shell.options_mut();
        if builtin.errexit {
            opts.exit_on_nonzero_command_exit = true;
        }
        if builtin.nounset {
            opts.treat_unset_variables_as_error = true;
        }
        if builtin.xtrace {
            opts.print_commands_and_arguments = true;
        }
        if builtin.verbose {
            opts.print_shell_input_lines = true;
        }
        if builtin.noglob {
            opts.disable_filename_globbing = true;
        }
        if builtin.noexec {
            opts.do_not_execute_commands = true;
        }
        if builtin.pipefail {
            opts.return_last_failure_from_pipeline = true;
        }
        if builtin.posix {
            opts.posix_mode = true;
        }
    }

    match builtin.target {
        SubshellTarget::CommandString { cmd, .. } => shell.run_dash_c_command(cmd).await,
        SubshellTarget::ScriptFile { script, args } => {
            let script_path = if Path::new(&script).is_absolute() {
                PathBuf::from(&script)
            } else {
                cwd.join(&script)
            };
            if !script_path.is_file() {
                let mut err_writer = shell.stderr();
                let _ = writeln!(
                    err_writer,
                    "{}: {script}: No such file or directory",
                    builtin.invoked_name
                );
                return Ok(ExecutionResult::new(127));
            }
            shell.run_script(&script_path, args.into_iter()).await
        }
        SubshellTarget::Stdin { .. } => {
            let script = stdin_script.unwrap_or_default();
            shell
                .run_string(
                    script,
                    &SourceInfo::from("stdin"),
                    &shell.default_exec_params(),
                )
                .await
        }
    }
}

impl Builtin<CnxShellExtensions> for SubshellBuiltin {
    type Error = brush_core::Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn execute(
        self,
        context: ExecutionContext<'_, CnxShellExtensions>,
    ) -> Result<ExecutionResult, Self::Error> {
        let cwd = context.shell.working_dir().to_path_buf();
        let force_fallback = context
            .shell
            .builtin_state::<FallbackBuiltinConfig>()
            .is_some_and(|cfg| cfg.force_fallback_builtins);
        let mut fds = HashMap::new();
        for (fd, open_file) in context.iter_fds() {
            fds.insert(fd, open_file);
        }
        let mut inherited_env = HashMap::new();
        for (key, _) in context.shell.env().iter_exported() {
            if let Some(val) = context.shell.env_str(key) {
                inherited_env.insert(key.clone(), val.into_owned());
            }
        }
        Box::pin(execute_subshell_builtin(
            self,
            cwd,
            fds,
            inherited_env,
            force_fallback,
        ))
        .await
    }
}

// ---------------------------------------------------------------------------
// Shell Construction & Execution
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrushRunOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

fn has_external_command_on_path(cmd_name: &str, path_var: Option<&std::ffi::OsStr>) -> bool {
    let Some(raw) = path_var else {
        return false;
    };
    if cfg!(windows) {
        let pathext = std::env::var_os("PATHEXT");
        resolve_windows_executable_in_env(cmd_name, Path::new("."), Some(raw), pathext.as_deref())
            .is_some()
    } else {
        std::env::split_paths(raw).any(|dir| dir.join(cmd_name).is_file())
    }
}

async fn create_embedded_brush_shell_internal(
    cwd: &Path,
    fds: Option<HashMap<ShellFd, OpenFile>>,
    env_overrides: Option<&HashMap<String, String>>,
    force_fallback_builtins: bool,
    shell_name: Option<String>,
    shell_args: Option<Vec<String>>,
) -> Result<Shell<CnxShellExtensions>> {
    let path_env = env_overrides
        .and_then(|m| {
            m.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
                .map(|(_, v)| std::ffi::OsString::from(v))
        })
        .or_else(|| std::env::var_os("PATH"));

    let mut builder = Shell::builder_with_extensions::<CnxShellExtensions>()
        .default_builtins(BuiltinSet::BashMode)
        .profile(ProfileLoadBehavior::Skip)
        .rc(RcLoadBehavior::Skip)
        .interactive(false)
        .login(false)
        .no_editing(true)
        .command_string_mode(shell_args.is_none())
        .kill_external_commands_on_drop(true)
        .working_dir(cwd.to_path_buf())
        .maybe_shell_name(shell_name)
        .maybe_shell_args(shell_args);

    for grep_name in ["grep", "egrep", "fgrep"] {
        if force_fallback_builtins || !has_external_command_on_path(grep_name, path_env.as_deref())
        {
            builder = builder.builtin(grep_name, Registration::of::<GrepBuiltin>());
        }
    }
    if force_fallback_builtins || !has_external_command_on_path("rg", path_env.as_deref()) {
        builder = builder.builtin("rg", Registration::of::<GrepBuiltin>());
    }
    if force_fallback_builtins || !has_external_command_on_path("which", path_env.as_deref()) {
        builder = builder.builtin("which", Registration::of::<WhichBuiltin>());
    }
    if force_fallback_builtins || !has_external_command_on_path("cat", path_env.as_deref()) {
        builder = builder.builtin("cat", Registration::of::<CatBuiltin>());
    }
    if force_fallback_builtins || !has_external_command_on_path("sed", path_env.as_deref()) {
        builder = builder.builtin("sed", Registration::of::<crate::sed_builtin::SedBuiltin>());
    }
    if force_fallback_builtins
        || cfg!(target_os = "windows")
        || !has_external_command_on_path("cp", path_env.as_deref())
    {
        builder = builder.builtin("cp", Registration::of::<CpEfsBuiltin>());
    }
    let mut discovered_off_path_git_dir: Option<PathBuf> = None;
    if !has_external_command_on_path("git", path_env.as_deref()) {
        match cnx_protocol::git_env::probe_host_git_status() {
            cnx_protocol::git_env::HostGitStatus::Installed { binary_path, .. } => {
                discovered_off_path_git_dir = binary_path.parent().map(Path::to_path_buf);
            }
            cnx_protocol::git_env::HostGitStatus::NotInstalled => {
                if !force_fallback_builtins {
                    builder = builder.builtin("git", Registration::of::<MissingGitBuiltin>());
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(ref raw_path) = path_env {
        for dir in std::env::split_paths(raw_path) {
            let lower = dir.to_string_lossy().to_ascii_lowercase();
            if !lower.contains("windowsapps") {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                let p = entry.path();
                let Some(ext) = p.extension().and_then(|e| e.to_str()) else {
                    continue;
                };
                if !ext.eq_ignore_ascii_case("exe") {
                    continue;
                }
                if !p.is_file() && is_windows_launchable_file(&p) {
                    if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                        builder = builder.builtin(
                            fname.to_string(),
                            Registration::of::<WindowsAppAliasBuiltin>(),
                        );
                    }
                    if let Some(stem) = p.file_stem().and_then(|n| n.to_str()) {
                        builder = builder.builtin(
                            stem.to_string(),
                            Registration::of::<WindowsAppAliasBuiltin>(),
                        );
                    }
                }
            }
        }
    }
    for subshell_name in ["sh", "bash"] {
        if force_fallback_builtins
            || !has_external_command_on_path(subshell_name, path_env.as_deref())
        {
            builder = builder.builtin(subshell_name, Registration::of::<SubshellBuiltin>());
        }
    }

    let build_res = if let Some(fd_map) = fds {
        builder.fds(fd_map).build().await
    } else {
        builder.build().await
    };
    let mut shell = build_res
        .map_err(|e| anyhow::anyhow!("failed initializing embedded brush shell: {e:#}"))?;
    shell.set_builtin_state(FallbackBuiltinConfig {
        force_fallback_builtins,
    });

    for (k, v) in [
        ("PYTHONUTF8", "1"),
        ("PYTHONIOENCODING", "utf-8"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GCM_INTERACTIVE", "never"),
    ] {
        if shell.env_str(k).is_none() {
            let mut var = ShellVariable::new(ShellValue::String(v.to_string()));
            var.export();
            let _ = shell.set_env_global(k, var);
        }
    }

    if let Some(overrides) = env_overrides {
        for (k, v) in overrides {
            let mut var = ShellVariable::new(ShellValue::String(v.clone()));
            var.export();
            let _ = shell.set_env_global(k, var);
        }
    }
    if let Some(git_dir) = discovered_off_path_git_dir {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let existing = shell
            .env_str("PATH")
            .map(|s| s.into_owned())
            .unwrap_or_default();
        let combined = if existing.is_empty() {
            git_dir.display().to_string()
        } else {
            format!("{}{sep}{existing}", git_dir.display())
        };
        let mut var = ShellVariable::new(ShellValue::String(combined));
        var.export();
        let _ = shell.set_env_global("PATH", var);
    }

    Ok(shell)
}

/// Builds an embedded non-interactive `brush` Bash shell rooted at `cwd`.
pub async fn create_embedded_brush_shell(
    cwd: &Path,
    fds: Option<HashMap<ShellFd, OpenFile>>,
    env_overrides: Option<&HashMap<String, String>>,
    force_fallback_builtins: bool,
) -> Result<Shell<CnxShellExtensions>> {
    create_embedded_brush_shell_internal(
        cwd,
        fds,
        env_overrides,
        force_fallback_builtins,
        None,
        None,
    )
    .await
}

/// Runs `command_str` in an isolated in-memory `brush` instance with optional `stdin_bytes`,
/// capturing stdout, stderr, and exit code.
pub async fn run_brush_command_with_stdin(
    cwd: &Path,
    command_str: &str,
    stdin_bytes: &[u8],
    env_overrides: Option<&HashMap<String, String>>,
    force_fallback_builtins: bool,
) -> Result<BrushRunOutput> {
    let (mut out_reader, out_writer) = std::io::pipe()?;
    let (mut err_reader, err_writer) = std::io::pipe()?;
    let (in_reader, mut in_writer) = std::io::pipe()?;

    let stdin_task = if stdin_bytes.is_empty() {
        drop(in_writer); // immediate EOF on stdin
        None
    } else {
        let payload = stdin_bytes.to_vec();
        Some(std::thread::spawn(move || {
            let _ = in_writer.write_all(&payload);
            let _ = in_writer.flush();
        }))
    };

    let mut fds = HashMap::new();
    fds.insert(
        OpenFiles::STDIN_FD,
        OpenFile::PipeReader(Arc::new(in_reader)),
    );
    fds.insert(
        OpenFiles::STDOUT_FD,
        OpenFile::PipeWriter(Arc::new(out_writer)),
    );
    fds.insert(
        OpenFiles::STDERR_FD,
        OpenFile::PipeWriter(Arc::new(err_writer)),
    );

    let out_task = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out_reader.read_to_end(&mut buf);
        buf
    });
    let err_task = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err_reader.read_to_end(&mut buf);
        buf
    });

    let mut shell =
        create_embedded_brush_shell(cwd, Some(fds), env_overrides, force_fallback_builtins).await?;
    let exec_res = shell
        .run_string(
            command_str,
            &SourceInfo::default(),
            &shell.default_exec_params(),
        )
        .await;
    drop(shell); // closes pipe readers/writers so helper threads finish cleanly

    if let Some(in_handle) = stdin_task {
        let _ = in_handle.join();
    }
    let stdout_bytes = out_task.join().unwrap_or_default();
    let stderr_bytes = err_task.join().unwrap_or_default();
    let stdout = crate::encoding::decode_process_output(&stdout_bytes);
    let mut stderr = crate::encoding::decode_process_output(&stderr_bytes);

    let exit_code = match exec_res {
        Ok(res) => u8::from(res.exit_code) as i32,
        Err(err) => {
            if !stderr.is_empty() && !stderr.ends_with('\n') {
                stderr.push('\n');
            }
            stderr.push_str(&format!("brush: {err:#}\n"));
            2
        }
    };

    Ok(BrushRunOutput {
        exit_code,
        stdout,
        stderr,
    })
}

/// Runs `command_str` in an isolated in-memory `brush` instance, capturing stdout, stderr, and exit code.
pub async fn run_brush_command_in_memory(
    cwd: &Path,
    command_str: &str,
    env_overrides: Option<&HashMap<String, String>>,
    force_fallback_builtins: bool,
) -> Result<BrushRunOutput> {
    run_brush_command_with_stdin(
        cwd,
        command_str,
        &[],
        env_overrides,
        force_fallback_builtins,
    )
    .await
}

/// Runs `command_str` synchronously inside the `--cnx-internal-brush-shell` helper mode,
/// writing directly to inherited process stdout/stderr and returning the Bash exit code.
pub fn run_brush_command_stdio_sync(cwd: &Path, command_str: &str) -> i32 {
    let run_on_fresh_rt = |cwd_buf: PathBuf, cmd_owned: String| -> i32 {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                eprintln!("cnx brush helper: failed building tokio runtime: {err}");
                return 125;
            }
        };

        rt.block_on(async move {
            let mut shell = match create_embedded_brush_shell(&cwd_buf, None, None, false).await {
                Ok(s) => s,
                Err(err) => {
                    eprintln!("cnx brush helper: {err:#}");
                    return 125;
                }
            };
            match shell
                .run_string(
                    &cmd_owned,
                    &SourceInfo::default(),
                    &shell.default_exec_params(),
                )
                .await
            {
                Ok(res) => u8::from(res.exit_code) as i32,
                Err(err) => {
                    eprintln!("brush: {err:#}");
                    2
                }
            }
        })
    };

    let cwd_buf = cwd.to_path_buf();
    let cmd_owned = command_str.to_string();
    let code = if tokio::runtime::Handle::try_current().is_ok() {
        match std::thread::Builder::new()
            .name("cnx-brush-shell".into())
            .spawn(move || run_on_fresh_rt(cwd_buf, cmd_owned))
        {
            Ok(handle) => handle.join().unwrap_or(125),
            Err(err) => {
                eprintln!("cnx brush helper: failed spawning helper thread: {err}");
                125
            }
        }
    } else {
        run_on_fresh_rt(cwd_buf, cmd_owned)
    };

    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_direct_program_args_argv_and_shell_command_consistently() {
        let direct = parse_shell_or_direct_arguments(&json!({
            "program": "git",
            "args": ["commit", "-m", "feat: add brush && direct argv"]
        }))
        .unwrap();
        assert_eq!(
            direct,
            ShellOrDirectCommand::Direct(DirectCommandSpec {
                program: "git".into(),
                args: vec![
                    "commit".into(),
                    "-m".into(),
                    "feat: add brush && direct argv".into()
                ],
            })
        );
        assert_eq!(
            extract_command_display_string(&json!({
                "program": "git",
                "args": ["commit", "-m", "feat: add brush && direct argv"]
            }))
            .as_deref(),
            Some("git commit -m 'feat: add brush && direct argv'")
        );

        let argv = parse_shell_or_direct_arguments(&json!({
            "argv": ["cargo", "test", "--lib"]
        }))
        .unwrap();
        assert_eq!(
            argv,
            ShellOrDirectCommand::Direct(DirectCommandSpec {
                program: "cargo".into(),
                args: vec!["test".into(), "--lib".into()],
            })
        );
        assert_eq!(
            extract_command_display_string(&json!({"argv": ["cargo", "test", "--lib"]})).as_deref(),
            Some("cargo test --lib")
        );

        let sh = parse_shell_or_direct_arguments(&json!({"command": "echo hi"})).unwrap();
        assert_eq!(sh, ShellOrDirectCommand::Shell("echo hi".into()));

        assert!(parse_shell_or_direct_arguments(&json!({})).is_err());
        assert!(parse_shell_or_direct_arguments(&json!({"program": "  "})).is_err());
    }

    #[test]
    fn resolves_windows_pathext_for_exe_cmd_and_bat() {
        let dir = tempfile::tempdir().unwrap();
        let node_bin = dir.path().join("nodejs");
        let cargo_bin = dir.path().join("cargo");
        std::fs::create_dir_all(&node_bin).unwrap();
        std::fs::create_dir_all(&cargo_bin).unwrap();

        let npm_cmd = node_bin.join("npm.cmd");
        let cargo_exe = cargo_bin.join("cargo.exe");
        std::fs::write(&npm_cmd, b"@echo off\r\n").unwrap();
        std::fs::write(&cargo_exe, b"MZ").unwrap();

        let path_var =
            std::ffi::OsString::from(format!("{};{}", node_bin.display(), cargo_bin.display()));
        let pathext = std::ffi::OsStr::new(".COM;.EXE;.BAT;.CMD");

        let hit_npm =
            resolve_windows_executable_in_env("npm", dir.path(), Some(&path_var), Some(pathext))
                .unwrap();
        assert_eq!(hit_npm, npm_cmd);
        assert!(is_windows_batch_script(&hit_npm));

        let hit_cargo =
            resolve_windows_executable_in_env("cargo", dir.path(), Some(&path_var), Some(pathext))
                .unwrap();
        assert_eq!(hit_cargo, cargo_exe);
        assert!(!is_windows_batch_script(&hit_cargo));

        // Relative script resolution with forward slashes
        let rel_hit = resolve_windows_executable_in_env(
            "nodejs/npm",
            dir.path(),
            Some(&path_var),
            Some(pathext),
        )
        .unwrap();
        assert_eq!(rel_hit, npm_cmd);
    }

    #[tokio::test]
    async fn embedded_brush_executes_heredoc_subshell_utf8_and_builtin_grep() {
        let ws = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(ws.path().join("src")).unwrap();
        std::fs::write(
            ws.path().join("src/demo.rs"),
            "fn alpha() {}\n// TODO: 中文注释校验\nfn beta() {}\n",
        )
        .unwrap();

        let script = r#"
set -euo pipefail
val=$(printf '%s' "你好_brush_0.6")
cat << 'EOF' | grep -in "target"
skip_line
TARGET_MATCH_LINE
EOF
grep -rn --include="*.rs" "中文注释" src
echo "VAL=$val"
"#;
        let out = run_brush_command_in_memory(ws.path(), script, None, true)
            .await
            .unwrap();
        assert_eq!(out.exit_code, 0, "stderr={}", out.stderr);
        assert!(
            out.stdout.contains("2:TARGET_MATCH_LINE"),
            "out={}",
            out.stdout
        );
        assert!(
            out.stdout.contains("src/demo.rs:2:// TODO: 中文注释校验"),
            "out={}",
            out.stdout
        );
        assert!(
            out.stdout.contains("VAL=你好_brush_0.6"),
            "out={}",
            out.stdout
        );

        // Non-zero exit code propagation
        let fail =
            run_brush_command_in_memory(ws.path(), "printf 'bad_err\n' >&2; exit 17", None, true)
                .await
                .unwrap();
        assert_eq!(fail.exit_code, 17);
        assert!(fail.stderr.contains("bad_err"));
    }
    #[tokio::test]
    async fn stdio_sync_runner_works_inside_active_tokio_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let code = run_brush_command_stdio_sync(tmp.path(), "true && (exit 23)");
        assert_eq!(code, 23);
    }

    #[tokio::test]
    async fn embedded_brush_supports_stdin_piping_and_fallback_sh_bash_subshells() {
        let ws = tempfile::tempdir().unwrap();
        let hook_dir = ws.path().join(".codex").join("hooks");
        std::fs::create_dir_all(&hook_dir).unwrap();
        std::fs::write(
            hook_dir.join("guard.sh"),
            "#!/usr/bin/env sh\nset -eu\npayload=\"$(cat)\"\nif printf '%s' \"$payload\" | grep -Fq 'SECRET_TOKEN'; then\n  printf 'blocked:%s:%s\\n' \"$1\" \"${HOOK_TAG:-none}\" >&2\n  exit 2\nfi\nprintf 'allowed:%s\\n' \"$1\"\n",
        )
        .unwrap();

        let mut envs = HashMap::new();
        envs.insert("HOOK_TAG".into(), "win-brush-pure".into());

        let blocked = run_brush_command_with_stdin(
            ws.path(),
            "sh .codex/hooks/guard.sh pre-tool",
            br#"{"prompt":"leak SECRET_TOKEN here"}"#,
            Some(&envs),
            true,
        )
        .await
        .unwrap();
        assert_eq!(blocked.exit_code, 2, "stdout={}", blocked.stdout);
        assert!(
            blocked.stderr.contains("blocked:pre-tool:win-brush-pure"),
            "stderr={}",
            blocked.stderr
        );

        let dash_c = run_brush_command_in_memory(
            ws.path(),
            "bash -euo pipefail -c 'printf \"%s|%s|%s\\n\" \"$0\" \"$1\" \"$2\"' custom0 alpha beta",
            Some(&envs),
            true,
        )
        .await
        .unwrap();
        assert_eq!(dash_c.exit_code, 0, "stderr={}", dash_c.stderr);
        assert_eq!(dash_c.stdout.trim(), "custom0|alpha|beta");
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_embedded_brush_spawns_native_exe_and_cmd_batch_shims() {
        let ws = tempfile::tempdir().unwrap();
        let tools_dir = ws.path().join("shim tools");
        std::fs::create_dir_all(&tools_dir).unwrap();
        let shim = tools_dir.join("emit-lines.cmd");
        std::fs::write(&shim, "@echo off\r\necho alpha-%~1\r\necho beta-%~2\r\n").unwrap();

        let base_path = std::env::var("PATH").unwrap_or_default();
        let mut envs = HashMap::new();
        envs.insert(
            "PATH".into(),
            format!("{};{base_path}", tools_dir.display()),
        );

        let out = run_brush_command_in_memory(
            ws.path(),
            r#"set -euo pipefail; emit-lines "first arg" "second_val" | grep -n "beta-second_val" && cmd.exe /d /c echo native_exe_ok"#,
            Some(&envs),
            false,
        )
        .await
        .unwrap();
        assert_eq!(out.exit_code, 0, "stderr={}", out.stderr);
        assert!(
            out.stdout.contains("2:beta-second_val"),
            "stdout={}",
            out.stdout
        );
        assert!(
            out.stdout.contains("native_exe_ok"),
            "stdout={}",
            out.stdout
        );
    }
}
