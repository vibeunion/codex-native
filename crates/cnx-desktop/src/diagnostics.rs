//! Debug/performance diagnostics: optional frame-time HUD, rotating log file,
//! and a redacted report that can be copied from the UI or printed via
//! `codex-native --debug-info`.

use super::*;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

const LOG_DIR_NAME: &str = "logs";
const LOG_FILE_NAME: &str = "codex-native.log";
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
const LOG_TAIL_LINES: usize = 80;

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
         - **Env Switches**: CODEX_NATIVE_DEBUG={} CODEX_NATIVE_PERF_HUD={} RUST_LOG={}\n",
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
        std::env::var("RUST_LOG").unwrap_or_else(|_| "(unset)".into()),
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
    append_log_tail(&mut out);
    file_browser::redact_diagnostic_text(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_report_names_renderer_and_redacts_secrets() {
        let fake_key = format!("{}{}", "sk-", "1234567890abcdefghij");
        let raw = format!("auth failure with {fake_key}");
        let workspace = Path::new("/Users/alice/project");
        let report = collect_debug_info(Some(workspace), "feat/debug", Some(&raw), None, true);
        assert!(report.contains("Codex Native Debug Info"));
        assert!(report.contains("Renderer"));
        assert!(report.contains("Performance HUD**: on"));
        assert!(report.contains("Local Diagnostic Report"));
        assert!(!report.contains(&fake_key));
        assert!(!report.contains("/Users/alice"));
    }
}
