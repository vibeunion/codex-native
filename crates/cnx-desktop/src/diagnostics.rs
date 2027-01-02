//! Debug/performance diagnostics: optional frame-time HUD, rotating log file,
//! panic/SEH/unlogged-exit capture (`logs/last-crash.log`), Windows `%LOCALAPPDATA%\CrashDumps`
//! inspection, and a redacted report that can be copied from the UI or printed via
//! `codex-native --debug-info`.

use super::*;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

const LOG_DIR_NAME: &str = "logs";
const LOG_FILE_NAME: &str = "codex-native.log";
const LAST_CRASH_FILE_NAME: &str = "last-crash.log";
const LAST_SIGNAL_BREADCRUMB_FILE: &str = "last_signal_exit.txt";
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
const LOG_TAIL_LINES: usize = 80;
const CRASH_LOG_TAIL_LINES: usize = 55;
const BACKFILL_PRIOR_LOG_LINES: usize = 25;
pub(crate) const WINDOWS_DISABLE_DCOMP_FLAG_FILE: &str = "windows-disable-dcomp";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CrashArtifactSummary {
    pub has_last_crash_log: bool,
    pub last_crash_excerpt: Option<String>,
    /// Matched `(file_name, size_bytes, modified_unix_secs)` sorted newest-first.
    pub crash_dumps: Vec<(String, u64, u64)>,
}

static STARTUP_WINDOW_OPENED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static PANIC_RECORDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn mark_startup_window_opened() {
    STARTUP_WINDOW_OPENED.store(true, std::sync::atomic::Ordering::Release);
}

#[cfg(any(target_os = "windows", test))]
fn is_early_renderer_crash_incident(inc: &cnx_app::crash_sentinel::UncleanExitRecord) -> bool {
    let lifetime_secs = inc
        .last_seen_at_epoch_secs
        .max(inc.detected_at_epoch_secs)
        .saturating_sub(inc.started_at_epoch_secs);
    let no_session_activity = !inc.was_executing
        && inc
            .session_id
            .as_deref()
            .is_none_or(|s| s.trim().is_empty());
    match inc.reason_code.as_str() {
        "startup_failure" => true,
        "windows_seh_exception" | "os_crash_dump" => !inc.was_executing && lifetime_secs <= 15,
        _ => no_session_activity && lifetime_secs > 0 && lifetime_secs <= 15,
    }
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn should_fallback_dcomp_from_sentinel(
    sentinel: &cnx_app::crash_sentinel::CrashSentinelState,
) -> bool {
    if sentinel
        .recent_unclean_exits
        .first()
        .is_some_and(is_early_renderer_crash_incident)
    {
        return true;
    }
    sentinel.consecutive_unclean_starts >= 3
        && sentinel.recent_unclean_exits.len() >= 3
        && sentinel
            .recent_unclean_exits
            .iter()
            .take(3)
            .all(is_early_renderer_crash_incident)
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn resolve_disable_direct_composition(
    explicit_env: Option<bool>,
    compat_env: Option<bool>,
    flag_file_present: bool,
    crash_loop_fallback: bool,
) -> bool {
    if let Some(explicit) = explicit_env {
        return explicit;
    }
    if let Some(compat) = compat_env {
        return compat;
    }
    flag_file_present || crash_loop_fallback
}

/// Persist the Windows DirectComposition compatibility flag file so the next
/// launch falls back to standard DXGI swapchain rendering.
pub(crate) fn persist_windows_disable_dcomp_flag() {
    #[cfg(target_os = "windows")]
    {
        if let Some(dir) = cnx_runtime::default_managed_data_dir() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join(WINDOWS_DISABLE_DCOMP_FLAG_FILE), b"1\n");
        }
    }
}

/// Record a fatal startup error (e.g. window/GPU creation failure) to
/// `logs/last-crash.log` so headless Windows GUI builds preserve diagnostics.
pub(crate) fn record_startup_failure(context: &str, detail: &str) {
    let unix_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let identity = cnx_runtime::AppIdentity::from_environment();
    let report = format!(
        "timestamp_unix={unix_secs}\n\
         timestamp_utc={}\n\
         app={} v{}\n\
         pid={}\n\
         os_arch={}/{}\n\
         kind=startup_failure\n\
         context={context}\n\
         message={detail}\n",
        cnx_app::crash_sentinel::format_epoch_utc(unix_secs),
        identity.brand_name,
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    tracing::error!("Fatal startup failure ({context}): {detail}");
    if let Some(crash_path) = last_crash_log_path() {
        if let Some(parent) = crash_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = cnx_protocol::paths::write_atomic_file_secure(&crash_path, report.as_bytes(), true);
    }
}

fn signal_breadcrumb_path_in_root(state_root: &Path) -> PathBuf {
    state_root.join(LAST_SIGNAL_BREADCRUMB_FILE)
}

fn parse_key_value_field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}=");
    text.lines()
        .find_map(|line| line.trim().strip_prefix(&prefix))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

pub(crate) fn inspect_unclean_exit_hint_in_paths(
    state_root: &Path,
    prev_started_at: u64,
    crash_log_path: Option<&Path>,
    crash_dumps: &[(String, u64, u64)],
) -> cnx_app::crash_sentinel::UncleanExitHint {
    let mut hint = cnx_app::crash_sentinel::UncleanExitHint::default();

    if let Some(crash_path) = crash_log_path {
        if let Ok(bytes) = std::fs::read(crash_path) {
            let text = String::from_utf8_lossy(&bytes);
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                let kind = parse_key_value_field(trimmed, "kind").unwrap_or("rust_panic");
                let embedded_ts = parse_key_value_field(trimmed, "timestamp_unix")
                    .and_then(|v| v.parse::<u64>().ok());
                let file_mtime = std::fs::metadata(crash_path)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let effective_ts = embedded_ts.unwrap_or(file_mtime);
                let is_fresh_trap = kind != "unclean_exit_detected_on_startup"
                    && (prev_started_at == 0 || effective_ts >= prev_started_at);
                if is_fresh_trap {
                    hint.has_fresh_crash_log = true;
                    hint.reason_code = Some(kind.to_string());
                    let summary = match kind {
                        "windows_seh_exception" => {
                            let code = parse_key_value_field(trimmed, "exception_code")
                                .unwrap_or("unknown");
                            let module = parse_key_value_field(trimmed, "faulting_module")
                                .unwrap_or("unknown_module");
                            format!("Native Windows SEH exception {code} in {module}")
                        }
                        "startup_failure" => {
                            let ctx =
                                parse_key_value_field(trimmed, "context").unwrap_or("startup");
                            let msg = parse_key_value_field(trimmed, "message")
                                .unwrap_or("fatal startup error");
                            format!("Startup failure ({ctx}): {msg}")
                        }
                        _ => {
                            let loc =
                                parse_key_value_field(trimmed, "location").unwrap_or("unknown");
                            let msg = parse_key_value_field(trimmed, "message")
                                .unwrap_or("unhandled Rust panic");
                            format!("Unhandled panic at {loc}: {msg}")
                        }
                    };
                    hint.reason_summary = Some(summary);
                }
            }
        }
    }

    let sig_path = signal_breadcrumb_path_in_root(state_root);
    if sig_path.is_file() {
        if let Ok(sig_raw) = std::fs::read_to_string(&sig_path) {
            if !hint.has_fresh_crash_log {
                let ctrl_name =
                    parse_key_value_field(&sig_raw, "ctrl_name").unwrap_or("OS_CLOSE_SIGNAL");
                hint.reason_code = Some("windows_console_signal".to_string());
                hint.reason_summary = Some(format!(
                    "Windows console/system close signal ({ctrl_name}) interrupted process before clean shutdown completed"
                ));
            }
        }
        let _ = std::fs::remove_file(&sig_path);
    }

    if !hint.has_fresh_crash_log && hint.reason_code.is_none() {
        if let Some((dump_name, dump_bytes, dump_mtime)) = crash_dumps
            .iter()
            .find(|(_, _, mtime)| prev_started_at == 0 || *mtime >= prev_started_at)
        {
            hint.reason_code = Some("os_crash_dump".to_string());
            hint.reason_summary = Some(format!(
                "OS crash minidump detected: {dump_name} ({dump_bytes} B, {})",
                cnx_app::crash_sentinel::format_epoch_utc(*dump_mtime)
            ));
        }
    }

    hint
}

fn build_unlogged_unclean_exit_report(
    identity_brand: &str,
    incident: &cnx_app::crash_sentinel::UncleanExitRecord,
    prior_log_tail: &str,
) -> String {
    let mut out = format!(
        "timestamp_unix={}\n\
         timestamp_utc={}\n\
         app={} v{}\n\
         os_arch={}/{}\n\
         kind=unclean_exit_detected_on_startup\n\
         previous_pid={}\n\
         previous_version={}\n\
         previous_started_at_unix={}\n\
         previous_started_at_utc={}\n\
         previous_last_seen_unix={}\n\
         previous_last_seen_utc={}\n\
         previous_workspace={}\n\
         previous_session_id={}\n\
         previous_session_title={}\n\
         previous_turn_was_executing={}\n\
         reason_code={}\n\
         message={}\n",
        incident.detected_at_epoch_secs,
        cnx_app::crash_sentinel::format_epoch_utc(incident.detected_at_epoch_secs),
        identity_brand,
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        incident
            .pid
            .map(|p| p.to_string())
            .unwrap_or_else(|| "unknown".into()),
        incident.app_version.as_deref().unwrap_or("unknown"),
        incident.started_at_epoch_secs,
        cnx_app::crash_sentinel::format_epoch_utc(incident.started_at_epoch_secs),
        incident.last_seen_at_epoch_secs,
        cnx_app::crash_sentinel::format_epoch_utc(incident.last_seen_at_epoch_secs),
        incident.workspace.as_deref().unwrap_or("(none)"),
        incident.session_id.as_deref().unwrap_or("(none)"),
        incident.session_title.as_deref().unwrap_or("(none)"),
        incident.was_executing,
        incident.reason_code,
        incident.reason_summary,
    );
    let trimmed_tail = prior_log_tail.trim();
    if !trimmed_tail.is_empty() {
        out.push_str("prior_log_tail:\n");
        out.push_str(trimmed_tail);
        out.push('\n');
    }
    out
}

fn read_prior_log_tail(max_lines: usize) -> String {
    let Some(path) = log_file_path() else {
        return String::new();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

/// Marks primary desktop process startup once per OS process, inspects any prior
/// abnormal exit, backfills `logs/last-crash.log` when the previous process disappeared
/// without hitting a Rust panic or SEH trap, and emits a structured startup log entry.
pub(crate) fn init_process_crash_sentinel() -> cnx_app::crash_sentinel::CrashSentinelState {
    let state_root = desktop_state::state_root();
    let now_secs = desktop_state::now();
    let pid = std::process::id();
    let prev = cnx_app::crash_sentinel::load_crash_sentinel_in_root(&state_root);
    let crash_path = last_crash_log_path();
    let dumps = windows_crash_dumps_dir()
        .map(|dir| scan_crash_dumps_in_dir(&dir, &current_exe_stem()))
        .unwrap_or_default();
    let inspect_prev = prev.in_progress || prev.pending_signal_reason.is_some();
    let hint = inspect_unclean_exit_hint_in_paths(
        &state_root,
        prev.last_started_at_epoch_secs,
        crash_path.as_deref(),
        &dumps,
    );
    let prior_log_tail = if inspect_prev || hint.has_fresh_crash_log {
        read_prior_log_tail(BACKFILL_PRIOR_LOG_LINES)
    } else {
        String::new()
    };
    let (sentinel, recorded_incident) =
        cnx_app::crash_sentinel::ensure_process_startup_marked_in_root(
            &state_root,
            now_secs,
            pid,
            env!("CARGO_PKG_VERSION"),
            &hint,
        );

    if let Some(ref incident) = recorded_incident {
        tracing::warn!(
            previous_pid = ?incident.pid,
            previous_version = ?incident.app_version,
            previous_started_utc = %cnx_app::crash_sentinel::format_epoch_utc(incident.started_at_epoch_secs),
            previous_last_seen_utc = %cnx_app::crash_sentinel::format_epoch_utc(incident.last_seen_at_epoch_secs),
            previous_workspace = ?incident.workspace,
            previous_session_id = ?incident.session_id,
            was_executing = incident.was_executing,
            reason_code = %incident.reason_code,
            reason = %incident.reason_summary,
            "Detected unclean exit from previous desktop session"
        );
        if !hint.has_fresh_crash_log {
            if let Some(ref target_crash_path) = crash_path {
                if let Some(parent) = target_crash_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let identity = cnx_runtime::AppIdentity::from_environment();
                let report = build_unlogged_unclean_exit_report(
                    &identity.brand_name,
                    incident,
                    &prior_log_tail,
                );
                let _ = cnx_protocol::paths::write_atomic_file_secure(
                    target_crash_path,
                    report.as_bytes(),
                    true,
                );
            }
        }
    }

    tracing::info!(
        pid,
        version = env!("CARGO_PKG_VERSION"),
        consecutive_unclean_starts = sentinel.consecutive_unclean_starts,
        safe_mode_recommended = sentinel.safe_mode_recommended,
        safe_mode_active = sentinel.safe_mode_active,
        "Desktop process startup sentinel initialized"
    );
    sentinel
}

/// Marks the desktop process as cleanly exited and removes any transient signal breadcrumb.
pub(crate) fn finalize_process_clean_shutdown() {
    if PANIC_RECORDED.load(std::sync::atomic::Ordering::Acquire) {
        tracing::warn!(
            pid = std::process::id(),
            "Skipping clean shutdown marker because a panic occurred during this session"
        );
        return;
    }
    let state_root = desktop_state::state_root();
    let _ = std::fs::remove_file(signal_breadcrumb_path_in_root(&state_root));
    let state =
        cnx_app::crash_sentinel::mark_clean_shutdown_in_root(&state_root, desktop_state::now());
    if !state.in_progress {
        tracing::info!(
            pid = std::process::id(),
            "Desktop process clean shutdown recorded"
        );
    }
}

/// Apply Windows DirectComposition compatibility fallback before GPUI creates the platform.
pub(crate) fn apply_windows_compat_rendering_env() {
    #[cfg(target_os = "windows")]
    {
        let explicit = env_flag("GPUI_DISABLE_DIRECT_COMPOSITION");
        if explicit.is_some() {
            return;
        }
        let compat = env_flag("CODEX_NATIVE_COMPAT_RENDER");
        let flag_file = cnx_runtime::default_managed_data_dir()
            .map(|dir| dir.join(WINDOWS_DISABLE_DCOMP_FLAG_FILE))
            .is_some_and(|path| path.is_file());
        let sentinel =
            cnx_app::crash_sentinel::load_crash_sentinel_in_root(&desktop_state::state_root());
        let crash_loop_fallback = should_fallback_dcomp_from_sentinel(&sentinel);
        if resolve_disable_direct_composition(explicit, compat, flag_file, crash_loop_fallback) {
            std::env::set_var("GPUI_DISABLE_DIRECT_COMPOSITION", "1");
            tracing::info!(
                flag_file,
                crash_loop_fallback,
                unclean_starts = sentinel.consecutive_unclean_starts,
                "Windows compatibility rendering enabled: DirectComposition disabled"
            );
        }
    }
}

pub(crate) fn env_flag(name: &str) -> Option<bool> {
    let raw = std::env::var(name).ok()?;
    let value = raw.trim().to_ascii_lowercase();
    match value.as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// `CODEX_NATIVE_DEBUG=1` is a temporary debug-mode switch that turns on the
/// performance HUD and debug-level logs when `RUST_LOG` is not set.
pub(crate) fn debug_mode_enabled() -> bool {
    env_flag("CODEX_NATIVE_DEBUG").unwrap_or(false)
}

/// The HUD is controlled by the persisted setting, with environment overrides
/// so a slow or headless launch can be diagnosed without opening Settings.
pub(crate) fn performance_hud_visible(preference: bool) -> bool {
    env_flag("CODEX_NATIVE_PERF_HUD")
        .or_else(|| env_flag("CODEX_NATIVE_DEBUG"))
        .unwrap_or(preference)
}

pub(crate) fn log_file_path() -> Option<PathBuf> {
    let dir = cnx_runtime::default_managed_data_dir()?;
    Some(dir.join(LOG_DIR_NAME).join(LOG_FILE_NAME))
}

pub(crate) fn last_crash_log_path() -> Option<PathBuf> {
    let dir = cnx_runtime::default_managed_data_dir()?;
    Some(dir.join(LOG_DIR_NAME).join(LAST_CRASH_FILE_NAME))
}

fn format_panic_payload(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

/// Installs a chained panic hook so GUI-subsystem Windows builds without a console
/// persist full panic location + forced backtrace into `logs/last-crash.log` and `tracing`.
pub(crate) fn install_panic_hook() {
    static HOOK_ONCE: Once = Once::new();
    HOOK_ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            PANIC_RECORDED.store(true, std::sync::atomic::Ordering::SeqCst);
            let unix_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let identity = cnx_runtime::AppIdentity::from_environment();
            let thread_name = std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_string();
            let location = info
                .location()
                .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
                .unwrap_or_else(|| "(unknown location)".to_string());
            let message = format_panic_payload(info.payload());
            let backtrace = std::backtrace::Backtrace::force_capture();
            let report = format!(
                "timestamp_unix={unix_secs}\n\
                 timestamp_utc={}\n\
                 kind=rust_panic\n\
                 app={} v{}\n\
                 pid={}\n\
                 os_arch={}/{}\n\
                 thread={thread_name}\n\
                 location={location}\n\
                 message={message}\n\
                 backtrace:\n{backtrace}\n",
                cnx_app::crash_sentinel::format_epoch_utc(unix_secs),
                identity.brand_name,
                env!("CARGO_PKG_VERSION"),
                std::process::id(),
                std::env::consts::OS,
                std::env::consts::ARCH,
            );
            tracing::error!("Unhandled panic on thread '{thread_name}' at {location}: {message}");
            cnx_app::crash_sentinel::record_signal_breadcrumb_in_root(
                &desktop_state::state_root(),
                &format!("rust_panic@{location}: {message}"),
                unix_secs,
            );
            if let Some(crash_path) = last_crash_log_path() {
                if let Some(parent) = crash_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = cnx_protocol::paths::write_atomic_file_secure(
                    &crash_path,
                    report.as_bytes(),
                    true,
                );
            }
            prev(info);
        }));
    });
}

#[cfg(any(target_os = "windows", test))]
struct StackAsciiBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
}

#[cfg(any(target_os = "windows", test))]
impl<const N: usize> StackAsciiBuf<N> {
    const fn new() -> Self {
        Self {
            buf: [0u8; N],
            len: 0,
        }
    }

    fn push_bytes(&mut self, bytes: &[u8]) {
        let avail = N.saturating_sub(self.len);
        let count = bytes.len().min(avail);
        self.buf[self.len..self.len + count].copy_from_slice(&bytes[..count]);
        self.len += count;
    }

    fn push_str(&mut self, s: &str) {
        self.push_bytes(s.as_bytes());
    }

    fn push_hex_u32(&mut self, val: u32) {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        let mut out = [0u8; 10];
        out[0] = b'0';
        out[1] = b'x';
        for i in 0..8 {
            let shift = (7 - i) * 4;
            out[2 + i] = HEX[((val >> shift) & 0xF) as usize];
        }
        self.push_bytes(&out);
    }

    fn push_hex_usize(&mut self, val: usize) {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        let digits = std::mem::size_of::<usize>() * 2;
        self.push_bytes(b"0x");
        for i in 0..digits {
            let shift = (digits - 1 - i) * 4;
            let nibble = ((val >> shift) & 0xF) as usize;
            self.push_bytes(&[HEX[nibble]]);
        }
    }

    fn push_dec_u32(&mut self, mut val: u32) {
        let mut tmp = [0u8; 10];
        let mut i = tmp.len();
        if val == 0 {
            self.push_bytes(b"0");
            return;
        }
        while val > 0 && i > 0 {
            i -= 1;
            tmp[i] = b'0' + (val % 10) as u8;
            val /= 10;
        }
        self.push_bytes(&tmp[i..]);
    }

    fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

#[cfg(any(target_os = "windows", test))]
fn format_native_exception_report_into<const N: usize>(
    out: &mut StackAsciiBuf<N>,
    version: &str,
    exception_code: u32,
    exception_address: usize,
    module_rva: Option<usize>,
    module_ascii: &[u8],
    thread_id: u32,
) {
    out.push_str("kind=windows_seh_exception\nversion=");
    out.push_str(version);
    out.push_str("\nexception_code=");
    out.push_hex_u32(exception_code);
    out.push_str("\nexception_address=");
    out.push_hex_usize(exception_address);
    out.push_str("\nthread_id=");
    out.push_dec_u32(thread_id);
    if let Some(rva) = module_rva {
        out.push_str("\nmodule_rva=");
        out.push_hex_usize(rva);
    }
    if !module_ascii.is_empty() {
        out.push_str("\nfaulting_module=");
        out.push_bytes(module_ascii);
    }
    out.push_str("\n");
}

#[cfg(any(target_os = "windows", test))]
fn console_ctrl_event_name(ctrl_type: u32) -> &'static str {
    match ctrl_type {
        0 => "CTRL_C_EVENT",
        1 => "CTRL_BREAK_EVENT",
        2 => "CTRL_CLOSE_EVENT",
        5 => "CTRL_LOGOFF_EVENT",
        6 => "CTRL_SHUTDOWN_EVENT",
        _ => "CTRL_UNKNOWN_EVENT",
    }
}

#[cfg(any(target_os = "windows", test))]
fn format_console_ctrl_breadcrumb_into<const N: usize>(
    out: &mut StackAsciiBuf<N>,
    version: &str,
    ctrl_type: u32,
    thread_id: u32,
) {
    out.push_str("kind=windows_console_ctrl_signal\nversion=");
    out.push_str(version);
    out.push_str("\nctrl_type=");
    out.push_dec_u32(ctrl_type);
    out.push_str("\nctrl_name=");
    out.push_str(console_ctrl_event_name(ctrl_type));
    out.push_str("\nthread_id=");
    out.push_dec_u32(thread_id);
    out.push_str("\n");
}

/// Installs a native Windows SEH unhandled-exception filter and console/system
/// shutdown control handler so non-panic native crashes and forced console/OS
/// shutdown signals leave stack-safe diagnostic evidence on disk.
pub(crate) fn install_native_crash_handler() {
    #[cfg(target_os = "windows")]
    {
        windows_seh::install();
    }
}

#[cfg(target_os = "windows")]
mod windows_seh {
    use super::*;
    use core::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;

    static CRASH_LOG_PATH_W: OnceLock<Vec<u16>> = OnceLock::new();
    static DCOMP_FLAG_PATH_W: OnceLock<Vec<u16>> = OnceLock::new();
    static SIGNAL_BREADCRUMB_PATH_W: OnceLock<Vec<u16>> = OnceLock::new();

    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
    const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: u32 = 0x0000_0002;
    const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x0000_0004;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const CREATE_ALWAYS: u32 = 2;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
    const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;

    #[repr(C)]
    struct ExceptionRecord {
        exception_code: u32,
        exception_flags: u32,
        exception_record: *const ExceptionRecord,
        exception_address: *const c_void,
        number_parameters: u32,
        exception_information: [usize; 15],
    }

    #[repr(C)]
    struct ExceptionPointers {
        exception_record: *const ExceptionRecord,
        context_record: *const c_void,
    }

    type UnhandledExceptionFilter = unsafe extern "system" fn(*const ExceptionPointers) -> i32;
    type HandlerRoutine = unsafe extern "system" fn(u32) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetUnhandledExceptionFilter(
            lp_top_level_exception_filter: Option<UnhandledExceptionFilter>,
        ) -> *const c_void;
        fn SetConsoleCtrlHandler(handler_routine: Option<HandlerRoutine>, add: i32) -> i32;
        fn GetCurrentThreadId() -> u32;
        fn GetModuleHandleExW(
            dw_flags: u32,
            lp_module_name: *const u16,
            ph_module: *mut *mut c_void,
        ) -> i32;
        fn GetModuleFileNameW(h_module: *mut c_void, lp_filename: *mut u16, n_size: u32) -> u32;
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: *mut c_void,
        ) -> *mut c_void;
        fn WriteFile(
            h_file: *mut c_void,
            lp_buffer: *const u8,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    fn to_wide_nul(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    unsafe fn write_bytes_wide(path_w: &[u16], bytes: &[u8]) {
        let handle = CreateFileW(
            path_w.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ,
            null(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return;
        }
        let mut written: u32 = 0;
        let _ = WriteFile(
            handle,
            bytes.as_ptr(),
            bytes.len() as u32,
            &mut written,
            null_mut(),
        );
        let _ = CloseHandle(handle);
    }

    unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> i32 {
        let tid = GetCurrentThreadId();
        let mut buf = StackAsciiBuf::<256>::new();
        format_console_ctrl_breadcrumb_into(&mut buf, env!("CARGO_PKG_VERSION"), ctrl_type, tid);
        if let Some(sig_path_w) = SIGNAL_BREADCRUMB_PATH_W.get() {
            write_bytes_wide(sig_path_w, buf.as_bytes());
        }
        0
    }

    unsafe extern "system" fn unhandled_exception_filter(info: *const ExceptionPointers) -> i32 {
        if info.is_null() {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let record_ptr = (*info).exception_record;
        if record_ptr.is_null() {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let record = &*record_ptr;
        let code = record.exception_code;
        let addr = record.exception_address as usize;
        let tid = GetCurrentThreadId();

        let mut module_handle: *mut c_void = null_mut();
        let mut module_rva: Option<usize> = None;
        let mut module_ascii = [0u8; 260];
        let mut module_ascii_len = 0usize;
        if !record.exception_address.is_null()
            && GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                record.exception_address.cast(),
                &mut module_handle,
            ) != 0
            && !module_handle.is_null()
        {
            module_rva = Some(addr.saturating_sub(module_handle as usize));
            let mut wide_name = [0u16; 260];
            let len = GetModuleFileNameW(
                module_handle,
                wide_name.as_mut_ptr(),
                wide_name.len() as u32,
            ) as usize;
            let capped = len.min(wide_name.len());
            for &unit in &wide_name[..capped] {
                if module_ascii_len >= module_ascii.len() {
                    break;
                }
                module_ascii[module_ascii_len] = if (0x20..=0x7E).contains(&unit) {
                    unit as u8
                } else {
                    b'?'
                };
                module_ascii_len += 1;
            }
        }

        let mut report = StackAsciiBuf::<1024>::new();
        format_native_exception_report_into(
            &mut report,
            env!("CARGO_PKG_VERSION"),
            code,
            addr,
            module_rva,
            &module_ascii[..module_ascii_len],
            tid,
        );

        if let Some(crash_path_w) = CRASH_LOG_PATH_W.get() {
            write_bytes_wide(crash_path_w, report.as_bytes());
        }
        if !STARTUP_WINDOW_OPENED.load(std::sync::atomic::Ordering::Acquire) {
            if let Some(flag_path_w) = DCOMP_FLAG_PATH_W.get() {
                write_bytes_wide(flag_path_w, b"1\n");
            }
        }
        EXCEPTION_CONTINUE_SEARCH
    }

    pub(super) fn install() {
        static SEH_ONCE: Once = Once::new();
        SEH_ONCE.call_once(|| {
            if let Some(crash_path) = last_crash_log_path() {
                if let Some(parent) = crash_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = CRASH_LOG_PATH_W.set(to_wide_nul(&crash_path));
            }
            if let Some(data_dir) = cnx_runtime::default_managed_data_dir() {
                let _ = std::fs::create_dir_all(&data_dir);
                let _ = DCOMP_FLAG_PATH_W
                    .set(to_wide_nul(&data_dir.join(WINDOWS_DISABLE_DCOMP_FLAG_FILE)));
            }
            let state_root = desktop_state::state_root();
            let _ = std::fs::create_dir_all(&state_root);
            let _ = SIGNAL_BREADCRUMB_PATH_W
                .set(to_wide_nul(&signal_breadcrumb_path_in_root(&state_root)));
            unsafe {
                let _ = SetUnhandledExceptionFilter(Some(unhandled_exception_filter));
                let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), 1);
            }
        });
    }
}

/// Scans `dir` for Windows WER minidumps matching `<exe_stem>.exe.*.dmp` or `<exe_stem>.*.dmp`,
/// returning `(file_name, size_bytes, modified_unix_secs)` sorted newest-first.
pub(crate) fn scan_crash_dumps_in_dir(dir: &Path, exe_stem: &str) -> Vec<(String, u64, u64)> {
    let stem = exe_stem.trim().to_ascii_lowercase();
    if stem.is_empty() || !dir.is_dir() {
        return Vec::new();
    }
    let prefix_exe = format!("{stem}.exe.");
    let prefix_plain = format!("{stem}.");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut matched = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".dmp") {
            continue;
        }
        if !(lower.starts_with(&prefix_exe) || lower.starts_with(&prefix_plain)) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        matched.push((name, meta.len(), mtime));
    }
    matched.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.0.cmp(&a.0)));
    matched
}

fn current_exe_stem() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "codex-native".to_string())
}

fn windows_crash_dumps_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|base| PathBuf::from(base).join("CrashDumps"))
}

pub(crate) fn inspect_recent_crash_artifacts() -> CrashArtifactSummary {
    let mut summary = CrashArtifactSummary::default();
    if let Some(path) = last_crash_log_path() {
        if let Ok(bytes) = std::fs::read(&path) {
            let text = String::from_utf8_lossy(&bytes);
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                summary.has_last_crash_log = true;
                let lines: Vec<&str> = trimmed.lines().collect();
                let head_end = lines.len().min(6);
                summary.last_crash_excerpt = Some(lines[..head_end].join(" | "));
            }
        }
    }
    if let Some(dump_dir) = windows_crash_dumps_dir() {
        summary.crash_dumps = scan_crash_dumps_in_dir(&dump_dir, &current_exe_stem());
    }
    summary
}

struct TeeWriter {
    file: Arc<Mutex<std::fs::File>>,
}

struct TeeGuard {
    file: Arc<Mutex<std::fs::File>>,
}

impl TeeWriter {
    fn new(file: std::fs::File) -> Self {
        Self {
            file: Arc::new(Mutex::new(file)),
        }
    }
}

impl<'a> MakeWriter<'a> for TeeWriter {
    type Writer = TeeGuard;

    fn make_writer(&'a self) -> Self::Writer {
        TeeGuard {
            file: Arc::clone(&self.file),
        }
    }
}

#[derive(Clone, Debug)]
struct WindowLifecycleBreadcrumb {
    recorded_at: std::time::Instant,
    unix_ms: u128,
    op: &'static str,
    window_id: Option<String>,
    detail: String,
    is_teardown: bool,
}

const MAX_WINDOW_BREADCRUMBS: usize = 32;
const TEARDOWN_DRAIN_GRACE_MS: u128 = 2_500;

static WINDOW_LIFECYCLE_RING: std::sync::OnceLock<
    Mutex<std::collections::VecDeque<WindowLifecycleBreadcrumb>>,
> = std::sync::OnceLock::new();

fn window_lifecycle_ring() -> &'static Mutex<std::collections::VecDeque<WindowLifecycleBreadcrumb>>
{
    WINDOW_LIFECYCLE_RING.get_or_init(|| {
        Mutex::new(std::collections::VecDeque::with_capacity(
            MAX_WINDOW_BREADCRUMBS,
        ))
    })
}

pub(crate) fn record_window_lifecycle_event(
    op: &'static str,
    window_id: Option<String>,
    detail: impl Into<String>,
) {
    let unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let op_lower = op.to_ascii_lowercase();
    let is_teardown = op_lower.contains("close")
        || op_lower.contains("remove")
        || op_lower.contains("dock_back")
        || op_lower.contains("destroy");
    let entry = WindowLifecycleBreadcrumb {
        recorded_at: std::time::Instant::now(),
        unix_ms,
        op,
        window_id,
        detail: detail.into(),
        is_teardown,
    };
    if let Ok(mut ring) = window_lifecycle_ring().lock() {
        if ring.len() >= MAX_WINDOW_BREADCRUMBS {
            ring.pop_front();
        }
        ring.push_back(entry);
    }
}

fn extract_window_id_token(line: &str) -> Option<String> {
    let start = line.find("WindowId(")?;
    let rest = &line[start..];
    let end_rel = rest.find(')')?;
    Some(rest[..=end_rel].to_string())
}

fn is_stale_window_dispatch_error_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let is_reentrant_not_found = lower.contains("window not found")
        && (lower.contains("reentrant_window")
            || lower.contains("hit-testing window controls")
            || lower.contains("dispatching input for window")
            || lower.contains("handling hover status change")
            || lower.contains("handling bounds change"));
    let is_win32_invalid_hwnd = line.contains("0x80070578")
        || line.contains("无效的窗口句柄")
        || lower.contains("invalid window handle");
    is_reentrant_not_found || is_win32_invalid_hwnd
}

pub(crate) fn should_suppress_benign_runtime_log_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.contains(" error ") || lower.starts_with("error ") {
        return false;
    }
    if !(lower.contains(" warn ") || lower.starts_with("warn ")) {
        return false;
    }
    let is_optional_font_probe = (lower.contains("failed to load font")
        || lower.contains("font not found")
        || lower.contains("unable to find font")
        || lower.contains("fallback font"))
        && (lower.contains("font")
            || lower.contains("directwrite")
            || lower.contains("dwrite")
            || lower.contains("font_kit")
            || lower.contains("core_text")
            || lower.contains("text_system"));
    let is_post_close_window_lookup = lower.contains("window not found")
        || lower.contains("invalid window handle")
        || lower.contains("window handle is no longer valid");
    is_optional_font_probe || is_post_close_window_lookup
}

pub(crate) fn transform_runtime_log_line_for_window_lifecycle(
    line: &str,
    debug_enabled: bool,
) -> Option<String> {
    if !debug_enabled && should_suppress_benign_runtime_log_line(line) {
        return None;
    }
    if !is_stale_window_dispatch_error_line(line) {
        return Some(line.to_string());
    }
    let target_win = extract_window_id_token(line);
    let now = std::time::Instant::now();
    let (matched_teardown, recent_summary) = if let Ok(ring) = window_lifecycle_ring().lock() {
        let matched = ring
            .iter()
            .rev()
            .find(|b| {
                if !b.is_teardown {
                    return false;
                }
                let elapsed_ms = now.saturating_duration_since(b.recorded_at).as_millis();
                if elapsed_ms > TEARDOWN_DRAIN_GRACE_MS {
                    return false;
                }
                match (&target_win, &b.window_id) {
                    (Some(t), Some(w)) => t == w,
                    _ => true,
                }
            })
            .cloned();
        let summary: Vec<String> = ring
            .iter()
            .rev()
            .take(5)
            .map(|b| {
                let age_ms = now.saturating_duration_since(b.recorded_at).as_millis();
                format!(
                    "{}@{}ms_ago(ts={},win={},detail={})",
                    b.op,
                    age_ms,
                    b.unix_ms,
                    b.window_id.as_deref().unwrap_or("-"),
                    b.detail
                )
            })
            .collect();
        (matched, summary.join("; "))
    } else {
        (None, String::new())
    };

    if let Some(td) = matched_teardown {
        let elapsed_ms = now.saturating_duration_since(td.recorded_at).as_millis();
        return Some(format!(
            "INFO cnx_desktop::window_lifecycle: [window_teardown_drain] ignored trailing platform event after teardown (window_id={}, last_op={}, detail={}, elapsed_ms={}ms)",
            target_win
                .as_deref()
                .or(td.window_id.as_deref())
                .unwrap_or("hwnd"),
            td.op,
            td.detail,
            elapsed_ms
        ));
    }

    let ops = if recent_summary.is_empty() {
        "none_recorded".to_string()
    } else {
        recent_summary
    };
    Some(format!(
        "{} [window_lifecycle_breadcrumb recent_ops=[{}]]",
        line.trim_end(),
        ops
    ))
}

impl Write for TeeGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Ok(text) = std::str::from_utf8(buf) {
            let debug_enabled = debug_mode_enabled();
            let mut out = String::with_capacity(text.len());
            for raw_line in text.split_inclusive('\n') {
                let has_nl = raw_line.ends_with('\n');
                let trimmed_nl = raw_line.trim_end_matches('\n').trim_end_matches('\r');
                if trimmed_nl.trim().is_empty() {
                    out.push_str(raw_line);
                    continue;
                }
                if let Some(rewritten) =
                    transform_runtime_log_line_for_window_lifecycle(trimmed_nl, debug_enabled)
                {
                    out.push_str(&rewritten);
                    if has_nl {
                        out.push('\n');
                    }
                }
            }
            if out.is_empty() {
                return Ok(buf.len());
            }
            let out_bytes = out.as_bytes();
            let _ = io::stderr().write_all(out_bytes);
            if let Ok(mut file) = self.file.lock() {
                let _ = file.write_all(out_bytes);
                let _ = file.flush();
            }
            return Ok(buf.len());
        }
        let _ = io::stderr().write_all(buf);
        if let Ok(mut file) = self.file.lock() {
            let _ = file.write_all(buf);
            let _ = file.flush();
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let _ = io::stderr().flush();
        if let Ok(mut file) = self.file.lock() {
            let _ = file.flush();
        }
        Ok(())
    }
}

fn open_log_file(path: &Path) -> Option<std::fs::File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok()?;
    }
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() > MAX_LOG_BYTES {
            let old = path.with_extension("log.old");
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::rename(path, &old);
        }
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}

/// Install structured logging to stderr and a rotating file under the managed
/// data directory. Suppresses per-frame `gpui::window::a11y` focus-node `INFO`
/// spam by default so lifecycle and error logs are never drowned out.
pub(crate) fn init_logging() {
    let default_filter = if debug_mode_enabled() {
        "debug,gpui::window::a11y=warn,gpui_fast::window::a11y=warn"
    } else {
        "info,gpui::window::a11y=warn,gpui_fast::window::a11y=warn,gpui::text_system=error,gpui_fast::text_system=error,font_kit=error"
    };
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter));
    if let Some(file) = log_file_path().and_then(|path| open_log_file(&path)) {
        use tracing_subscriber::prelude::*;
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(TeeWriter::new(file)),
            )
            .try_init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
}

fn renderer_backend_summary() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "GPUI Fast 0.1.24 / Direct3D 11 (gpui-fast-windows + gpui-fast-d3d11)"
    }
    #[cfg(target_os = "macos")]
    {
        "GPUI Fast 0.1.24 / Metal (gpui-fast-macos)"
    }
    #[cfg(target_os = "linux")]
    {
        "GPUI Fast 0.1.24 / wgpu (gpui-fast-linux)"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        "GPUI Fast 0.1.24"
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RuntimeDebugSnapshot {
    pub viewport: String,
    pub scale_factor: Option<f32>,
    pub refresh_hz: Option<f32>,
    pub appearance: String,
    pub display: Option<String>,
    pub frame_telemetry: Option<crate::frame_telemetry::FrameTelemetrySnapshot>,
}

impl RuntimeDebugSnapshot {
    pub(crate) fn capture(window: &Window, cx: &App) -> Self {
        let viewport = crate::window_geometry::effective_viewport_size(window);
        let refresh_hz = window
            .refresh_interval(cx)
            .filter(|interval| !interval.is_zero())
            .map(|interval| 1.0 / interval.as_secs_f32());
        let display = window.display(cx).map(|display| {
            let bounds = display.bounds();
            format!(
                "id={:?} bounds={}x{} at ({}, {})",
                display.id(),
                bounds.size.width,
                bounds.size.height,
                bounds.origin.x,
                bounds.origin.y
            )
        });
        Self {
            viewport: format!("{}x{}", viewport.width, viewport.height),
            scale_factor: Some(window.scale_factor()),
            refresh_hz,
            appearance: format!("{:?}", window.appearance()),
            display,
            frame_telemetry: None,
        }
    }
}

fn append_crash_diagnostics(out: &mut String) {
    let sentinel =
        cnx_app::crash_sentinel::load_crash_sentinel_in_root(&desktop_state::state_root());
    let artifacts = inspect_recent_crash_artifacts();
    out.push_str("\n### Startup Sentinel & Crash Diagnostics\n");
    out.push_str(&format!(
        "- **Startup Sentinel**: unclean_starts={} unclean_exit_streak={} in_progress={} safe_mode_recommended={} safe_mode_active={}\n",
        sentinel.consecutive_unclean_starts,
        sentinel.unclean_exit_streak(),
        sentinel.in_progress,
        sentinel.safe_mode_recommended,
        sentinel.safe_mode_active,
    ));
    out.push_str(&format!(
        "- **Current Process / Last Clean Exit**: pid={} started={} last_clean_exit={}\n",
        sentinel
            .last_pid
            .map(|p| p.to_string())
            .unwrap_or_else(|| std::process::id().to_string()),
        cnx_app::crash_sentinel::format_epoch_utc(sentinel.last_started_at_epoch_secs),
        sentinel
            .last_clean_exit_at_epoch_secs
            .map(cnx_app::crash_sentinel::format_epoch_utc)
            .unwrap_or_else(|| "none".into()),
    ));
    if sentinel.recent_unclean_exits.is_empty() {
        out.push_str("- **Recorded Unclean Exits**: none\n");
    } else {
        out.push_str(&format!(
            "- **Recorded Unclean Exits ({} recent)**:\n",
            sentinel.recent_unclean_exits.len()
        ));
        for (idx, inc) in sentinel.recent_unclean_exits.iter().take(5).enumerate() {
            out.push_str(&format!(
                "  {}. last_seen=`{}` (started=`{}`, detected=`{}`) pid={} v={} executing={} workspace=`{}` session=`{}` (`{}`) reason=`{}` — {}\n",
                idx + 1,
                cnx_app::crash_sentinel::format_epoch_utc(inc.last_seen_at_epoch_secs),
                cnx_app::crash_sentinel::format_epoch_utc(inc.started_at_epoch_secs),
                cnx_app::crash_sentinel::format_epoch_utc(inc.detected_at_epoch_secs),
                inc.pid
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "n/a".into()),
                inc.app_version.as_deref().unwrap_or("n/a"),
                inc.was_executing,
                inc.workspace.as_deref().unwrap_or("n/a"),
                inc.session_title.as_deref().unwrap_or("n/a"),
                inc.session_id.as_deref().unwrap_or("n/a"),
                inc.reason_code,
                inc.reason_summary,
            ));
        }
    }
    let crash_log_display = last_crash_log_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "(unavailable)".into());
    out.push_str(&format!(
        "- **Last Crash Log**: `{crash_log_display}` (present={})\n",
        artifacts.has_last_crash_log
    ));
    if artifacts.crash_dumps.is_empty() {
        out.push_str("- **OS Crash Dumps**: none detected for current executable\n");
    } else {
        out.push_str(&format!(
            "- **OS Crash Dumps ({} matched)**:\n",
            artifacts.crash_dumps.len()
        ));
        for (name, bytes, mtime) in artifacts.crash_dumps.iter().take(10) {
            out.push_str(&format!("  - `{name}` ({bytes} B, mtime_unix={mtime})\n"));
        }
    }
    if artifacts.has_last_crash_log {
        if let Some(path) = last_crash_log_path() {
            if let Ok(bytes) = std::fs::read(&path) {
                let text = String::from_utf8_lossy(&bytes);
                let lines: Vec<&str> = text.lines().collect();
                let end = lines.len().min(CRASH_LOG_TAIL_LINES);
                out.push_str(&format!(
                    "\n#### Last Crash / Unclean Exit Excerpt (first {end} lines)\n```\n{}\n```\n",
                    lines[..end].join("\n")
                ));
            }
        }
    }
}

fn append_log_tail(out: &mut String) {
    let Some(path) = log_file_path() else {
        return;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return;
    }
    let start = lines.len().saturating_sub(LOG_TAIL_LINES);
    out.push_str(&format!(
        "\n### Recent Log Tail ({LOG_TAIL_LINES} lines max)\n```\n{}\n```\n",
        lines[start..].join("\n")
    ));
}

/// Build the redacted report used by the UI copy actions and `--debug-info`.
pub(crate) fn collect_debug_info(
    workspace: Option<&Path>,
    active_branch: &str,
    last_error: Option<&str>,
    runtime: Option<&RuntimeDebugSnapshot>,
    performance_hud: bool,
) -> String {
    let identity = cnx_runtime::AppIdentity::from_environment();
    let exe = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "(unavailable)".into());
    let data_dir = cnx_runtime::default_managed_data_dir()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "(unavailable)".into());
    let log_path = log_file_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "(unavailable)".into());
    let compat_flag_path = cnx_runtime::default_managed_data_dir()
        .map(|dir| dir.join(WINDOWS_DISABLE_DCOMP_FLAG_FILE));
    let mut out = format!(
        "## Codex Native Debug Info\n\
         - **App**: {} v{}\n\
         - **Build**: {}\n\
         - **Features**: codex-harness={} cnx-native={} nsh-ui={} elygate={}\n\
         - **OS / Arch**: {} / {}\n\
         - **Executable**: `{}`\n\
         - **Data Dir**: `{}`\n\
         - **Log File**: `{}`\n\
         - **Renderer**: {}\n\
         - **Performance HUD**: {}\n\
         - **Env Switches**: CODEX_NATIVE_DEBUG={} CODEX_NATIVE_PERF_HUD={} CODEX_NATIVE_COMPAT_RENDER={} GPUI_DISABLE_DIRECT_COMPOSITION={} RUST_LOG={}\n\
         - **Compat Flag File**: `{}` (exists={})\n",
        identity.brand_name,
        env!("CARGO_PKG_VERSION"),
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        cfg!(feature = "codex-harness"),
        cfg!(feature = "cnx-native"),
        cfg!(feature = "nsh-ui"),
        cfg!(feature = "elygate"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        exe,
        data_dir,
        log_path,
        renderer_backend_summary(),
        if performance_hud { "on" } else { "off" },
        std::env::var("CODEX_NATIVE_DEBUG").unwrap_or_else(|_| "(unset)".into()),
        std::env::var("CODEX_NATIVE_PERF_HUD").unwrap_or_else(|_| "(unset)".into()),
        std::env::var("CODEX_NATIVE_COMPAT_RENDER").unwrap_or_else(|_| "(unset)".into()),
        std::env::var("GPUI_DISABLE_DIRECT_COMPOSITION").unwrap_or_else(|_| "(unset)".into()),
        std::env::var("RUST_LOG").unwrap_or_else(|_| "(unset)".into()),
        compat_flag_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(unavailable)".into()),
        compat_flag_path.as_ref().is_some_and(|p| p.is_file()),
    );
    if let Some(runtime) = runtime {
        out.push_str(&format!(
            "- **Window**: viewport `{}` scale `{}` refresh `{}` appearance `{}`\n",
            runtime.viewport,
            runtime
                .scale_factor
                .map(|v| format!("{v:.2}x"))
                .unwrap_or_else(|| "n/a".into()),
            runtime
                .refresh_hz
                .map(|hz| format!("{hz:.1} Hz"))
                .unwrap_or_else(|| "n/a".into()),
            runtime.appearance,
        ));
        if let Some(display) = runtime.display.as_deref() {
            out.push_str(&format!("- **Display**: `{display}`\n"));
        }
        if let Some(ft) = runtime.frame_telemetry.as_ref() {
            out.push('\n');
            out.push_str(&ft.format_markdown_summary());
        }
    }
    if let Some(workspace) = workspace {
        out.push('\n');
        out.push_str(&file_browser::collect_local_environment_report(
            workspace,
            active_branch,
            last_error,
        ));
    }
    append_crash_diagnostics(&mut out);
    append_log_tail(&mut out);
    file_browser::redact_diagnostic_text(&out)
}

#[cfg(test)]
mod tests {
    use super::{
        build_unlogged_unclean_exit_report, format_console_ctrl_breadcrumb_into,
        format_native_exception_report_into, inspect_unclean_exit_hint_in_paths,
        resolve_disable_direct_composition, scan_crash_dumps_in_dir,
        should_fallback_dcomp_from_sentinel, signal_breadcrumb_path_in_root, StackAsciiBuf,
    };

    #[test]
    fn resolve_disable_direct_composition_respects_explicit_and_fallback_flags() {
        assert!(!resolve_disable_direct_composition(
            Some(false),
            Some(true),
            true,
            true
        ));
        assert!(resolve_disable_direct_composition(
            Some(true),
            None,
            false,
            false
        ));
        assert!(resolve_disable_direct_composition(
            None,
            Some(true),
            false,
            false
        ));
        assert!(!resolve_disable_direct_composition(
            None,
            Some(false),
            true,
            true
        ));
        assert!(resolve_disable_direct_composition(None, None, true, false));
        assert!(resolve_disable_direct_composition(None, None, false, true));
        assert!(!resolve_disable_direct_composition(
            None, None, false, false
        ));

        let clean = cnx_app::crash_sentinel::CrashSentinelState::default();
        assert!(!should_fallback_dcomp_from_sentinel(&clean));
        let first_normal_start = cnx_app::crash_sentinel::CrashSentinelState {
            consecutive_unclean_starts: 0,
            in_progress: true,
            ..Default::default()
        };
        assert!(!should_fallback_dcomp_from_sentinel(&first_normal_start));
        let unclean = cnx_app::crash_sentinel::CrashSentinelState {
            consecutive_unclean_starts: 1,
            in_progress: true,
            safe_mode_recommended: true,
            safe_mode_active: true,
            ..Default::default()
        };
        assert!(!should_fallback_dcomp_from_sentinel(&unclean));

        let startup_crash = cnx_app::crash_sentinel::CrashSentinelState {
            consecutive_unclean_starts: 1,
            recent_unclean_exits: vec![cnx_app::crash_sentinel::UncleanExitRecord {
                started_at_epoch_secs: 1_000,
                detected_at_epoch_secs: 1_003,
                last_seen_at_epoch_secs: 1_002,
                reason_code: "windows_seh_exception".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(should_fallback_dcomp_from_sentinel(&startup_crash));
    }

    #[test]
    fn format_native_exception_and_console_ctrl_reports_write_stack_only_ascii() {
        let mut buf = StackAsciiBuf::<512>::new();
        format_native_exception_report_into(
            &mut buf,
            "0.4.28",
            0xC000_0005,
            0x0000_7FF7_1234_5678,
            Some(0x0004_5678),
            b"C:\\Windows\\System32\\d3d11.dll",
            4242,
        );
        let text = std::str::from_utf8(buf.as_bytes()).unwrap();
        assert!(text.contains("kind=windows_seh_exception"));
        assert!(text.contains("exception_code=0xC0000005"));
        assert!(text.contains("thread_id=4242"));
        assert!(text.contains("faulting_module=C:\\Windows\\System32\\d3d11.dll"));

        let mut sig_buf = StackAsciiBuf::<256>::new();
        format_console_ctrl_breadcrumb_into(&mut sig_buf, "0.40.17", 6, 77);
        let sig_text = std::str::from_utf8(sig_buf.as_bytes()).unwrap();
        assert!(sig_text.contains("kind=windows_console_ctrl_signal"));
        assert!(sig_text.contains("ctrl_name=CTRL_SHUTDOWN_EVENT"));
    }

    #[test]
    fn inspect_unclean_exit_hint_and_backfill_report_cover_signal_and_forced_kill() {
        let dir = tempfile::tempdir().unwrap();
        let sig_path = signal_breadcrumb_path_in_root(dir.path());
        std::fs::write(
            &sig_path,
            "kind=windows_console_ctrl_signal\nctrl_name=CTRL_CLOSE_EVENT\n",
        )
        .unwrap();
        let hint = inspect_unclean_exit_hint_in_paths(dir.path(), 100, None, &[]);
        assert!(!hint.has_fresh_crash_log);
        assert_eq!(hint.reason_code.as_deref(), Some("windows_console_signal"));
        assert!(!sig_path.exists());

        let (_, inc) = cnx_app::crash_sentinel::mark_startup_begin_with_hint_in_root(
            dir.path(),
            100,
            Some(8888),
            Some("0.40.17"),
            &cnx_app::crash_sentinel::UncleanExitHint::default(),
        );
        assert!(inc.is_none());
        let (_, inc2) = cnx_app::crash_sentinel::mark_startup_begin_with_hint_in_root(
            dir.path(),
            200,
            Some(9999),
            Some("0.40.17"),
            &hint,
        );
        let report =
            build_unlogged_unclean_exit_report("Anyong", &inc2.unwrap(), "2026-12-24 INFO turn");
        assert!(report.contains("kind=unclean_exit_detected_on_startup"));
        assert!(report.contains("previous_pid=8888"));
        assert!(report.contains("reason_code=windows_console_signal"));
        assert!(report.contains("CTRL_CLOSE_EVENT"));
    }

    #[test]
    fn scan_crash_dumps_filters_by_exe_stem_case_insensitively() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("cnx_crash_dump_scan_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("anyong.exe.1234.dmp"), vec![0u8; 16]).unwrap();
        std::fs::write(dir.join("ANYONG.EXE.5678.DMP"), vec![0u8; 32]).unwrap();
        std::fs::write(dir.join("other.exe.9999.dmp"), vec![0u8; 8]).unwrap();
        std::fs::write(dir.join("anyong.exe.1234.txt"), vec![0u8; 8]).unwrap();

        let hits = scan_crash_dumps_in_dir(&dir, "anyong");
        assert_eq!(hits.len(), 2);
        assert!(hits
            .iter()
            .all(|(name, _, _)| name.to_ascii_lowercase().starts_with("anyong.exe.")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn benign_font_and_closed_window_warnings_are_filtered_while_errors_pass_through() {
        assert!(super::should_suppress_benign_runtime_log_line(
            "2026-12-31T08:00:00Z  WARN gpui_fast::text_system: DirectWrite failed to load font Bahnschrift"
        ));
        assert!(super::should_suppress_benign_runtime_log_line(
            "2026-12-31T08:00:01Z  WARN gpui::window: window not found for deferred notification"
        ));
        assert!(!super::should_suppress_benign_runtime_log_line(
            "2026-12-31T08:00:02Z ERROR gpui_fast::text_system: DirectWrite fatal device error"
        ));
        assert!(!super::should_suppress_benign_runtime_log_line(
            "2026-12-31T08:00:03Z  WARN cnx_desktop::mcp: server disconnected"
        ));
    }

    #[test]
    fn reentrant_window_post_close_drain_is_downgraded_while_live_anomalies_keep_breadcrumbs() {
        let unexpected = super::transform_runtime_log_line_for_window_lifecycle(
            "2026-12-31T08:10:00Z ERROR gpui::fast::misc::reentrant_window: dispatching input for window WindowId(99v1): window not found",
            false,
        )
        .expect("unexpected anomaly must remain visible");
        assert!(unexpected.contains("ERROR"));
        assert!(unexpected.contains("[window_lifecycle_breadcrumb recent_ops="));

        super::record_window_lifecycle_event(
            "quick_ask_close",
            Some("WindowId(7v2)".to_string()),
            "QuickAskView submit",
        );
        let drained = super::transform_runtime_log_line_for_window_lifecycle(
            "2026-12-31T08:10:01Z ERROR gpui::fast::misc::reentrant_window: hit-testing window controls for window WindowId(7v2): window not found",
            false,
        )
        .expect("post-close drain emits structured info line");
        assert!(drained.starts_with("INFO cnx_desktop::window_lifecycle: [window_teardown_drain]"));
        assert!(drained.contains("last_op=quick_ask_close"));
        assert!(drained.contains("WindowId(7v2)"));

        let hwnd_drained = super::transform_runtime_log_line_for_window_lifecycle(
            "2026-12-31T08:10:01Z ERROR : 无效的窗口句柄。 (0x80070578)",
            false,
        )
        .expect("post-close 0x80070578 emits structured info line");
        assert!(hwnd_drained.contains("[window_teardown_drain]"));
    }
}
