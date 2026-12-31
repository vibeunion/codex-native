use anyhow::{bail, Context, Result};
use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_EXTERNAL_REAPERS: usize = 16;
static ACTIVE_EXTERNAL_REAPERS: AtomicUsize = AtomicUsize::new(0);

struct ExternalReaperSlot;
impl Drop for ExternalReaperSlot {
    fn drop(&mut self) {
        ACTIVE_EXTERNAL_REAPERS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn spawn_reaped_detached(mut cmd: Command) -> std::io::Result<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    if ACTIVE_EXTERNAL_REAPERS.fetch_add(1, Ordering::AcqRel) < MAX_EXTERNAL_REAPERS {
        if std::thread::Builder::new()
            .name("ext-reap".into())
            .spawn(move || {
                let _slot = ExternalReaperSlot;
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
                while std::time::Instant::now() < deadline {
                    match child.try_wait() {
                        Ok(Some(_)) | Err(_) => return,
                        Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
                    }
                }
            })
            .is_err()
        {
            ACTIVE_EXTERNAL_REAPERS.fetch_sub(1, Ordering::AcqRel);
        }
    } else {
        ACTIVE_EXTERNAL_REAPERS.fetch_sub(1, Ordering::AcqRel);
    }
    Ok(())
}

pub(crate) fn launch_in_default_browser(target: &OsStr) -> Result<()> {
    #[cfg(target_os = "macos")]
    let cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(target);
        c
    };
    #[cfg(target_os = "windows")]
    let cmd = {
        let raw_str = target.to_string_lossy();
        let has_nested_scheme = raw_str
            .get(8..)
            .is_some_and(|rest| rest.contains("http://") || rest.contains("https://"));
        if has_nested_scheme {
            let mut c = std::process::Command::new("rundll32.exe");
            cnx_protocol::process::hide_std_console_window(&mut c);
            c.arg("url.dll,FileProtocolHandler").arg(target);
            c
        } else {
            let mut c = std::process::Command::new("cmd.exe");
            cnx_protocol::process::hide_std_console_window(&mut c);
            c.args(["/d", "/s", "/c", "start", ""]).arg(target);
            c
        }
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(target);
        c
    };
    spawn_reaped_detached(cmd).context("无法启动默认浏览器")?;
    Ok(())
}

pub(crate) fn external_http_url(url: &str) -> Result<reqwest::Url> {
    let parsed = reqwest::Url::parse(url).context("链接格式无效")?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        bail!("只允许打开不含凭据的 HTTP(S) 链接");
    }
    Ok(parsed)
}

pub fn open_external_url(url: &str) -> Result<()> {
    let parsed = external_http_url(url)?;
    launch_in_default_browser(OsStr::new(parsed.as_str()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalTarget {
    Cursor,
    VsCode,
    Zed,
    Windsurf,
    IntelliJ,
    RustRover,
    Xcode,
    Ghostty,
    ITerm2,
    Finder,
    Terminal,
}

impl ExternalTarget {
    pub fn label(self, is_zh: bool) -> &'static str {
        match self {
            Self::Cursor => "Cursor",
            Self::VsCode => "VS Code",
            Self::Zed => "Zed",
            Self::Windsurf => "Windsurf",
            Self::IntelliJ => "IntelliJ IDEA",
            Self::RustRover => "RustRover",
            Self::Xcode => "Xcode",
            Self::Ghostty => "Ghostty",
            Self::ITerm2 => "iTerm2",
            Self::Finder => {
                if cfg!(target_os = "macos") {
                    if is_zh {
                        "在访达中显示 (Finder)"
                    } else {
                        "Reveal in Finder"
                    }
                } else if is_zh {
                    "在文件管理器中打开"
                } else {
                    "Reveal in File Manager"
                }
            }
            Self::Terminal => {
                if is_zh {
                    "在系统终端中打开"
                } else {
                    "Open in Terminal"
                }
            }
        }
    }

    pub fn short_label(self, is_zh: bool) -> &'static str {
        match self {
            Self::Finder => {
                if cfg!(target_os = "macos") {
                    if is_zh {
                        "访达"
                    } else {
                        "Finder"
                    }
                } else if is_zh {
                    "文件"
                } else {
                    "Files"
                }
            }
            Self::Terminal => {
                if is_zh {
                    "终端"
                } else {
                    "Terminal"
                }
            }
            Self::IntelliJ => "IDEA",
            other => other.label(is_zh),
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Cursor => "cursor",
            Self::VsCode => "vscode",
            Self::Zed => "zed",
            Self::Windsurf => "windsurf",
            Self::IntelliJ => "intellij",
            Self::RustRover => "rustrover",
            Self::Xcode => "xcode",
            Self::Ghostty => "ghostty",
            Self::ITerm2 => "iterm2",
            Self::Finder => "finder",
            Self::Terminal => "terminal",
        }
    }

    pub fn from_key(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cursor" => Some(Self::Cursor),
            "vscode" | "code" => Some(Self::VsCode),
            "zed" => Some(Self::Zed),
            "windsurf" => Some(Self::Windsurf),
            "intellij" | "idea" => Some(Self::IntelliJ),
            "rustrover" => Some(Self::RustRover),
            "xcode" => Some(Self::Xcode),
            "ghostty" => Some(Self::Ghostty),
            "iterm2" | "iterm" => Some(Self::ITerm2),
            "finder" | "explorer" | "files" => Some(Self::Finder),
            "terminal" => Some(Self::Terminal),
            _ => None,
        }
    }

    fn cli_name(self) -> Option<&'static str> {
        match self {
            Self::Cursor => Some("cursor"),
            Self::VsCode => Some("code"),
            Self::Zed => Some("zed"),
            Self::Windsurf => Some("windsurf"),
            Self::IntelliJ => Some("idea"),
            Self::RustRover => Some("rustrover"),
            Self::Xcode => Some("xed"),
            Self::Ghostty => Some("ghostty"),
            Self::ITerm2 | Self::Finder | Self::Terminal => None,
        }
    }

    #[cfg(target_os = "macos")]
    fn macos_app_name(self) -> Option<&'static str> {
        match self {
            Self::Cursor => Some("Cursor"),
            Self::VsCode => Some("Visual Studio Code"),
            Self::Zed => Some("Zed"),
            Self::Windsurf => Some("Windsurf"),
            Self::IntelliJ => Some("IntelliJ IDEA"),
            Self::RustRover => Some("RustRover"),
            Self::Xcode => Some("Xcode"),
            Self::Ghostty => Some("Ghostty"),
            Self::ITerm2 => Some("iTerm"),
            Self::Finder => Some("Finder"),
            Self::Terminal => Some("Terminal"),
        }
    }
}

fn command_exists(bin: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&paths) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return true;
        }
        #[cfg(target_os = "windows")]
        {
            for ext in ["exe", "cmd", "bat"] {
                if dir.join(format!("{bin}.{ext}")).is_file() {
                    return true;
                }
            }
        }
    }
    false
}

fn is_target_available(target: ExternalTarget) -> bool {
    match target {
        ExternalTarget::Finder | ExternalTarget::Terminal => true,
        _ => {
            #[cfg(target_os = "macos")]
            if let Some(app_name) = target.macos_app_name() {
                if Path::new(&format!("/Applications/{app_name}.app")).exists() {
                    return true;
                }
            }
            target.cli_name().is_some_and(command_exists)
        }
    }
}

pub fn detect_available_targets() -> Vec<ExternalTarget> {
    let all = [
        ExternalTarget::Cursor,
        ExternalTarget::VsCode,
        ExternalTarget::Zed,
        ExternalTarget::Windsurf,
        ExternalTarget::IntelliJ,
        ExternalTarget::RustRover,
        ExternalTarget::Xcode,
        ExternalTarget::Ghostty,
        ExternalTarget::ITerm2,
        ExternalTarget::Finder,
        ExternalTarget::Terminal,
    ];
    all.into_iter()
        .filter(|t| is_target_available(*t))
        .collect()
}

type TargetsCache = std::sync::Mutex<(Option<std::time::Instant>, Vec<ExternalTarget>)>;

fn targets_cache_slot() -> &'static TargetsCache {
    static CACHE: std::sync::OnceLock<TargetsCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new((None, Vec::new())))
}

fn spawn_targets_refresh() {
    static REFRESHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if REFRESHING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("detect-targets".into())
        .spawn(move || {
            let detected = detect_available_targets();
            if let Ok(mut guard) = targets_cache_slot().lock() {
                *guard = (Some(std::time::Instant::now()), detected);
            }
            REFRESHING.store(false, Ordering::Release);
        });
    if spawned.is_err() {
        REFRESHING.store(false, Ordering::Release);
    }
}

pub fn warm_available_targets_cache() {
    let needs_refresh = targets_cache_slot()
        .lock()
        .ok()
        .is_none_or(|g| g.0.is_none());
    if needs_refresh {
        spawn_targets_refresh();
    }
}

pub fn cached_available_targets() -> Vec<ExternalTarget> {
    const TTL: std::time::Duration = std::time::Duration::from_secs(60);
    if let Ok(guard) = targets_cache_slot().lock() {
        if let Some(ts) = guard.0 {
            if ts.elapsed() < TTL {
                return guard.1.clone();
            }
            let stale = guard.1.clone();
            drop(guard);
            spawn_targets_refresh();
            return stale;
        }
    }
    spawn_targets_refresh();
    vec![ExternalTarget::Finder, ExternalTarget::Terminal]
}

pub fn preferred_ide_target() -> ExternalTarget {
    let ide_order = [
        ExternalTarget::Cursor,
        ExternalTarget::VsCode,
        ExternalTarget::Zed,
        ExternalTarget::Windsurf,
        ExternalTarget::RustRover,
        ExternalTarget::IntelliJ,
        ExternalTarget::Xcode,
    ];
    for target in ide_order {
        if is_target_available(target) {
            return target;
        }
    }
    ExternalTarget::Finder
}

pub fn build_open_at_line_args(
    target: ExternalTarget,
    file_path: &Path,
    line: usize,
) -> Option<(String, Vec<String>)> {
    let ln = line.max(1);
    let path_str = file_path.to_string_lossy();
    match target {
        ExternalTarget::Cursor | ExternalTarget::VsCode | ExternalTarget::Windsurf => {
            let bin = target.cli_name()?;
            Some((bin.into(), vec!["-g".into(), format!("{path_str}:{ln}")]))
        }
        ExternalTarget::Zed => Some(("zed".into(), vec![format!("{path_str}:{ln}")])),
        ExternalTarget::IntelliJ | ExternalTarget::RustRover => {
            let bin = target.cli_name()?;
            Some((
                bin.into(),
                vec!["--line".into(), ln.to_string(), path_str.into_owned()],
            ))
        }
        ExternalTarget::Xcode => Some((
            "xed".into(),
            vec!["--line".into(), ln.to_string(), path_str.into_owned()],
        )),
        ExternalTarget::Ghostty
        | ExternalTarget::ITerm2
        | ExternalTarget::Finder
        | ExternalTarget::Terminal => None,
    }
}

pub fn open_file_at_line_in(
    target: ExternalTarget,
    workspace: &Path,
    rel_path: &str,
    line: usize,
) -> Result<()> {
    let clean = rel_path.trim().trim_start_matches(['/', '\\']);
    anyhow::ensure!(!clean.is_empty(), "Invalid file path");
    let canonical_ws = std::fs::canonicalize(workspace)
        .with_context(|| format!("Workspace does not exist: {}", workspace.display()))?;
    let full = std::fs::canonicalize(workspace.join(clean))
        .with_context(|| format!("File does not exist: {clean}"))?;
    anyhow::ensure!(
        full.starts_with(&canonical_ws),
        "Refused to open path outside workspace: {clean}"
    );
    if let Some((bin, args)) = build_open_at_line_args(target, &full, line) {
        if command_exists(&bin) {
            let mut cmd = Command::new(&bin);
            cmd.args(&args);
            spawn_reaped_detached(cmd).with_context(|| format!("Failed to launch {bin}"))?;
            return Ok(());
        }
    }
    open_workspace_in(target, &full)
}

pub fn open_workspace_in(target: ExternalTarget, path: &Path) -> Result<()> {
    if !path.exists() {
        bail!("Workspace path does not exist: {}", path.display());
    }

    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        match target {
            ExternalTarget::Finder => {
                cmd.arg(path);
            }
            _ => {
                if let Some(app_name) = target.macos_app_name() {
                    cmd.args(["-a", app_name]).arg(path);
                } else {
                    cmd.arg(path);
                }
            }
        }
        spawn_reaped_detached(cmd)
            .with_context(|| format!("Failed to open {} via macOS `open`", path.display()))?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    {
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        match target {
            ExternalTarget::Finder => {
                let mut cmd = Command::new("xdg-open");
                cmd.arg(dir);
                spawn_reaped_detached(cmd).context("Failed to launch xdg-open")?;
            }
            ExternalTarget::Terminal => {
                let mut cmd = Command::new("x-terminal-emulator");
                cmd.current_dir(dir);
                spawn_reaped_detached(cmd).context("Failed to launch terminal")?;
            }
            _ => {
                let bin = target.cli_name().unwrap_or("xdg-open");
                let mut cmd = Command::new(bin);
                cmd.arg(path);
                spawn_reaped_detached(cmd).with_context(|| format!("Failed to launch {bin}"))?;
            }
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        match target {
            ExternalTarget::Finder => {
                let mut cmd = Command::new("explorer");
                if path.is_file() {
                    cmd.arg(format!("/select,{}", path.display()));
                } else {
                    cmd.arg(path);
                }
                spawn_reaped_detached(cmd)?;
            }
            ExternalTarget::Terminal => {
                let mut cmd = Command::new("cmd");
                cmd.args(["/c", "start", "cmd"]).current_dir(dir);
                spawn_reaped_detached(cmd)?;
            }
            _ => {
                let bin = target.cli_name().unwrap_or("explorer");
                let mut cmd = Command::new(bin);
                cmd.arg(path);
                spawn_reaped_detached(cmd)?;
            }
        }
        Ok(())
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = target;
        bail!("Unsupported platform")
    }
}

pub fn reveal_path_in_file_manager(path: &Path) -> Result<()> {
    if !path.exists() {
        bail!("Path does not exist: {}", path.display());
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        cmd.args(["-R"]).arg(path);
        spawn_reaped_detached(cmd)
            .with_context(|| format!("Failed to reveal {} in Finder", path.display()))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("explorer");
        cmd.arg(format!("/select,{}", path.display()));
        spawn_reaped_detached(cmd)
            .with_context(|| format!("Failed to reveal {} in Explorer", path.display()))?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        let mut cmd = Command::new("xdg-open");
        cmd.arg(dir);
        spawn_reaped_detached(cmd)
            .with_context(|| format!("Failed to reveal {} via xdg-open", dir.display()))?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        bail!("Unsupported platform")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_available_targets_always_includes_finder_and_terminal() {
        let targets = detect_available_targets();
        assert!(targets.contains(&ExternalTarget::Finder));
        assert!(targets.contains(&ExternalTarget::Terminal));
    }

    #[test]
    fn open_workspace_in_rejects_missing_directory() {
        let missing = Path::new("/nonexistent/codex-native-test-path-xyz");
        let err = open_workspace_in(ExternalTarget::Finder, missing).unwrap_err();
        assert!(err.to_string().contains("does not exist"));
    }

    #[test]
    fn builds_open_at_line_cli_args_for_ides() {
        let f = Path::new("/tmp/repo/src/main.rs");
        assert_eq!(
            build_open_at_line_args(ExternalTarget::Cursor, f, 42),
            Some((
                "cursor".into(),
                vec!["-g".into(), "/tmp/repo/src/main.rs:42".into()]
            ))
        );
        assert_eq!(
            build_open_at_line_args(ExternalTarget::Zed, f, 10),
            Some(("zed".into(), vec!["/tmp/repo/src/main.rs:10".into()]))
        );
        assert_eq!(
            build_open_at_line_args(ExternalTarget::RustRover, f, 7),
            Some((
                "rustrover".into(),
                vec!["--line".into(), "7".into(), "/tmp/repo/src/main.rs".into()]
            ))
        );
        assert!(reveal_path_in_file_manager(Path::new("/nonexistent/wave15-file")).is_err());
    }

    #[test]
    fn browser_links_only_allow_http_without_credentials() {
        for url in [
            "javascript:alert(1)",
            "file:///tmp/widget.html",
            "data:text/html,test",
            "https://user:pass@example.com",
            "https://user@example.com",
            "--help",
        ] {
            assert!(super::external_http_url(url).is_err(), "{url}");
        }
        let parsed = super::external_http_url("HTTPS://EXAMPLE.COM/hello world?q=a&b=c").unwrap();
        assert_eq!(parsed.as_str(), "https://example.com/hello%20world?q=a&b=c");
    }

    #[test]
    fn open_file_at_line_in_rejects_escape_and_allows_double_dot_filename_check() {
        let ws = tempfile::tempdir().unwrap();
        let escape = open_file_at_line_in(ExternalTarget::Finder, ws.path(), "../escape.txt", 1)
            .unwrap_err()
            .to_string();
        assert!(
            escape.contains("outside workspace") || escape.contains("does not exist"),
            "unexpected error: {escape}"
        );
        let valid_name = open_file_at_line_in(ExternalTarget::Finder, ws.path(), "a..b.rs", 1)
            .unwrap_err()
            .to_string();
        assert!(
            valid_name.contains("does not exist"),
            "unexpected error: {valid_name}"
        );
    }
}
