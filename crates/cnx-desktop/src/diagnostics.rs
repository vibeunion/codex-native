//! Debug/performance diagnostics: optional frame-time HUD, rotating log file,
//! panic crash capture (`logs/last-crash.log`), Windows `%LOCALAPPDATA%\CrashDumps`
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
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
const LOG_TAIL_LINES: usize = 80;
const CRASH_LOG_TAIL_LINES: usize = 45;
pub(crate) const WINDOWS_DISABLE_DCOMP_FLAG_FILE: &str = "windows-disable-dcomp";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CrashArtifactSummary {
    pub has_last_crash_log: bool,
    pub last_crash_excerpt: Option<String>,
    /// Matched `(file_name, size_bytes, modified_unix_secs)` sorted newest-first.
    pub crash_dumps: Vec<(String, u64, u64)>,
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn resolve_disable_direct_composition(
    explicit_env: Option<bool>,
    compat_env: Option<bool>,
    flag_file_present: bool,
) -> bool {
    if let Some(explicit) = explicit_env {
        return explicit;
    }
    if let Some(compat) = compat_env {
        return compat;
    }
    flag_file_present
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
        if resolve_disable_direct_composition(explicit, compat, flag_file) {
            std::env::set_var("GPUI_DISABLE_DIRECT_COMPOSITION", "1");
            tracing::info!("Windows compatibility rendering enabled: DirectComposition disabled");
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
                 app={} v{}\n\
                 os_arch={}/{}\n\
                 thread={thread_name}\n\
                 location={location}\n\
                 message={message}\n\
                 backtrace:\n{backtrace}\n",
                identity.brand_name,
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
            );
            tracing::error!("Unhandled panic on thread '{thread_name}' at {location}: {message}");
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

impl Write for TeeGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = io::stderr().write_all(buf);
        if let Ok(mut file) = self.file.lock() {
            let _ = file.write_all(buf);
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
/// data directory. GUI-subsystem Windows builds have no visible stderr, so the
/// file is what makes startup/GPU/driver logs retrievable.
pub(crate) fn init_logging() {
    let default_filter = if debug_mode_enabled() {
        "debug"
    } else {
        "info"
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
        "GPUI Fast 0.1.23 / Direct3D 11 (gpui-fast-windows + gpui-fast-d3d11)"
    }
    #[cfg(target_os = "macos")]
    {
        "GPUI Fast 0.1.23 / Metal (gpui-fast-macos)"
    }
    #[cfg(target_os = "linux")]
    {
        "GPUI Fast 0.1.23 / wgpu (gpui-fast-linux)"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        "GPUI Fast 0.1.23"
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
        let viewport = window.viewport_size();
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
    let artifacts = inspect_recent_crash_artifacts();
    out.push_str("\n### Crash & Dump Diagnostics\n");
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
                    "\n#### Last Panic Excerpt (first {end} lines)\n```\n{}\n```\n",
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
    use super::{resolve_disable_direct_composition, scan_crash_dumps_in_dir};

    #[test]
    fn resolve_disable_direct_composition_respects_explicit_and_fallback_flags() {
        assert!(!resolve_disable_direct_composition(
            Some(false),
            Some(true),
            true
        ));
        assert!(resolve_disable_direct_composition(Some(true), None, false));
        assert!(resolve_disable_direct_composition(None, Some(true), false));
        assert!(!resolve_disable_direct_composition(None, Some(false), true));
        assert!(resolve_disable_direct_composition(None, None, true));
        assert!(!resolve_disable_direct_composition(None, None, false));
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
}
