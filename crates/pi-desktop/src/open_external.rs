use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::{Command, Stdio};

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
            Some((bin.into(), vec!["--line".into(), ln.to_string(), path_str.into_owned()]))
        }
        ExternalTarget::Xcode => Some(("xed".into(), vec!["--line".into(), ln.to_string(), path_str.into_owned()])),
        ExternalTarget::Ghostty | ExternalTarget::ITerm2 | ExternalTarget::Finder | ExternalTarget::Terminal => None,
    }
}

pub fn open_file_at_line_in(
    target: ExternalTarget,
    workspace: &Path,
    rel_path: &str,
    line: usize,
) -> Result<()> {
    let clean = rel_path.trim().trim_start_matches('/');
    anyhow::ensure!(!clean.is_empty() && !clean.contains(".."), "Invalid file path");
    let full = workspace.join(clean);
    if !full.exists() {
        bail!("File does not exist: {}", full.display());
    }
    if let Some((bin, args)) = build_open_at_line_args(target, &full, line) {
        if command_exists(&bin) {
            Command::new(&bin)
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .with_context(|| format!("Failed to launch {bin}"))?;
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
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("Failed to open {} via macOS `open`", path.display()))?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    {
        match target {
            ExternalTarget::Finder => {
                Command::new("xdg-open")
                    .arg(path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .context("Failed to launch xdg-open")?;
            }
            ExternalTarget::Terminal => {
                Command::new("x-terminal-emulator")
                    .current_dir(path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .context("Failed to launch terminal")?;
            }
            _ => {
                let bin = target.cli_name().unwrap_or("xdg-open");
                Command::new(bin)
                    .arg(path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .with_context(|| format!("Failed to launch {bin}"))?;
            }
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        match target {
            ExternalTarget::Finder => {
                Command::new("explorer").arg(path).spawn()?;
            }
            ExternalTarget::Terminal => {
                Command::new("cmd")
                    .args(["/c", "start", "cmd"])
                    .current_dir(path)
                    .spawn()?;
            }
            _ => {
                let bin = target.cli_name().unwrap_or("explorer");
                Command::new(bin).arg(path).spawn()?;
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
            Some(("cursor".into(), vec!["-g".into(), "/tmp/repo/src/main.rs:42".into()]))
        );
        assert_eq!(
            build_open_at_line_args(ExternalTarget::Zed, f, 10),
            Some(("zed".into(), vec!["/tmp/repo/src/main.rs:10".into()]))
        );
        assert_eq!(
            build_open_at_line_args(ExternalTarget::RustRover, f, 7),
            Some(("rustrover".into(), vec!["--line".into(), "7".into(), "/tmp/repo/src/main.rs".into()]))
        );
    }
}
