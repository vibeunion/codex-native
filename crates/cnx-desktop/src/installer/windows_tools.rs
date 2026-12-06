#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use crate::i18n::Language;
use std::fmt;
use std::path::{Path, PathBuf};

pub const COREUTILS_DIR_NAME: &str = "coreutils";
pub const COREUTILS_EXE_NAME: &str = "coreutils.exe";
pub const COREUTILS_BIN_DIR: &str = "bin";
pub const COREUTILS_VERSION: &str = "2026.9.3";
pub const COREUTILS_REPO_URL: &str = "https://github.com/microsoft/coreutils";

pub const PWSH_MIN_SUPPORTED: (u32, u32) = (7, 4);
pub const PWSH_RECOMMENDED: (u32, u32) = (7, 6);
pub const PWSH_WINGET_INSTALL_CMD: &str =
    "winget install --id Microsoft.PowerShell --source winget";
pub const PWSH_WINGET_UPGRADE_CMD: &str =
    "winget upgrade --id Microsoft.PowerShell --source winget";
pub const PWSH_DOWNLOAD_URL: &str = "https://github.com/PowerShell/PowerShell/releases/latest";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Parse a PowerShell version string such as `"5.1.22621.4391"`, `"7.4.6"`, or `"7.6.0-preview.1"`.
pub fn parse_powershell_version(raw: &str) -> Option<SemVer> {
    let token = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .split(['-', '+', ' '])
        .next()?
        .trim();
    if token.is_empty() {
        return None;
    }
    let mut parts = token.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = match parts.next() {
        Some(part) => part.parse::<u32>().ok()?,
        None => 0,
    };
    Some(SemVer::new(major, minor, patch))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerShellStatusKind {
    UpToDate,
    OutdatedPwsh7,
    LegacyWindowsPowerShellOnly,
    NotDetected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerShellInfo {
    pub pwsh_version: Option<SemVer>,
    pub windows_powershell_version: Option<SemVer>,
    pub kind: PowerShellStatusKind,
}

impl PowerShellInfo {
    pub fn not_detected() -> Self {
        Self {
            pwsh_version: None,
            windows_powershell_version: None,
            kind: PowerShellStatusKind::NotDetected,
        }
    }

    pub fn classify(pwsh: Option<SemVer>, win_ps: Option<SemVer>) -> Self {
        let kind = match pwsh {
            Some(ver) => {
                if ver.major > PWSH_RECOMMENDED.0
                    || (ver.major == PWSH_RECOMMENDED.0 && ver.minor >= PWSH_RECOMMENDED.1)
                {
                    PowerShellStatusKind::UpToDate
                } else {
                    PowerShellStatusKind::OutdatedPwsh7
                }
            }
            None if win_ps.is_some() => PowerShellStatusKind::LegacyWindowsPowerShellOnly,
            None => PowerShellStatusKind::NotDetected,
        };
        Self {
            pwsh_version: pwsh,
            windows_powershell_version: win_ps,
            kind,
        }
    }

    pub fn needs_upgrade_notice(&self) -> bool {
        matches!(
            self.kind,
            PowerShellStatusKind::LegacyWindowsPowerShellOnly | PowerShellStatusKind::OutdatedPwsh7
        )
    }

    pub fn upgrade_command(&self) -> &'static str {
        if self.pwsh_version.is_some() {
            PWSH_WINGET_UPGRADE_CMD
        } else {
            PWSH_WINGET_INSTALL_CMD
        }
    }

    pub fn banner_message(&self, language: Language) -> Option<String> {
        match self.kind {
            PowerShellStatusKind::LegacyWindowsPowerShellOnly => {
                let ver = self
                    .windows_powershell_version
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "5.x".to_string());
                Some(match language {
                    Language::Chinese => format!(
                        "检测到当前仅安装 Windows PowerShell {ver}；建议升级到最新 PowerShell 7（推荐 {}.{}+）以完整兼容 Coreutils。",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                    Language::English => format!(
                        "Only Windows PowerShell {ver} detected; upgrade to the latest PowerShell 7 ({}.{}+ recommended) for full Coreutils support.",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                })
            }
            PowerShellStatusKind::OutdatedPwsh7 => {
                let ver = self.pwsh_version.unwrap_or_else(|| SemVer::new(7, 0, 0));
                let below_min = ver.major < PWSH_MIN_SUPPORTED.0
                    || (ver.major == PWSH_MIN_SUPPORTED.0 && ver.minor < PWSH_MIN_SUPPORTED.1);
                Some(match (language, below_min) {
                    (Language::Chinese, true) => format!(
                        "当前 PowerShell 版本为 {ver}（Coreutils 需要 {}.{}+），建议升级至 {}.{}+ 最新版。",
                        PWSH_MIN_SUPPORTED.0,
                        PWSH_MIN_SUPPORTED.1,
                        PWSH_RECOMMENDED.0,
                        PWSH_RECOMMENDED.1
                    ),
                    (Language::English, true) => format!(
                        "PowerShell {ver} is installed (Coreutils requires {}.{}+); upgrade to PowerShell {}.{}+ (latest).",
                        PWSH_MIN_SUPPORTED.0,
                        PWSH_MIN_SUPPORTED.1,
                        PWSH_RECOMMENDED.0,
                        PWSH_RECOMMENDED.1
                    ),
                    (Language::Chinese, false) => format!(
                        "当前 PowerShell 版本为 {ver}，建议升级至 {}.{}+ 最新版以支持 ~ 路径展开和完整 Coreutils 兼容性。",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                    (Language::English, false) => format!(
                        "PowerShell {ver} is installed; upgrade to PowerShell {}.{}+ (latest) for ~ expansion and full Coreutils compatibility.",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                })
            }
            PowerShellStatusKind::UpToDate | PowerShellStatusKind::NotDetected => None,
        }
    }

    pub fn status_summary(&self, language: Language) -> String {
        match self.kind {
            PowerShellStatusKind::UpToDate => {
                let ver = self
                    .pwsh_version
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| format!("{}.{}+", PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1));
                match language {
                    Language::Chinese => format!("已安装 PowerShell {ver}（已是推荐版本）"),
                    Language::English => format!("PowerShell {ver} installed (recommended)"),
                }
            }
            PowerShellStatusKind::OutdatedPwsh7 => {
                let ver = self
                    .pwsh_version
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "7.x".to_string());
                match language {
                    Language::Chinese => format!(
                        "当前 PowerShell {ver}，建议升级到 PowerShell {}.{}+ 最新版",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                    Language::English => format!(
                        "PowerShell {ver} detected; upgrade to PowerShell {}.{}+ (latest) recommended",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                }
            }
            PowerShellStatusKind::LegacyWindowsPowerShellOnly => {
                let ver = self
                    .windows_powershell_version
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "5.x".to_string());
                match language {
                    Language::Chinese => format!(
                        "仅检测到 Windows PowerShell {ver}，建议升级到 PowerShell 7（{}.{}+ 最新版）",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                    Language::English => format!(
                        "Windows PowerShell {ver} only; upgrade to PowerShell 7 ({}.{}+ latest) recommended",
                        PWSH_RECOMMENDED.0, PWSH_RECOMMENDED.1
                    ),
                }
            }
            PowerShellStatusKind::NotDetected => match language {
                Language::Chinese => "正在检测或未检测到 PowerShell".to_string(),
                Language::English => "PowerShell not detected".to_string(),
            },
        }
    }

    pub fn cli_upgrade_hint(&self) -> Option<String> {
        let message = self.banner_message(Language::Chinese)?;
        Some(format!(
            "{message}\n  · 安装/升级命令: {}\n  · 官方下载页:   {}",
            self.upgrade_command(),
            PWSH_DOWNLOAD_URL
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub enum CoreutilsStatus {
    BundledInstalled { bin_dir: PathBuf },
    SystemInstalled { path: PathBuf },
    NotInstalled,
}

impl CoreutilsStatus {
    pub fn status_summary(&self, language: Language) -> String {
        match self {
            Self::BundledInstalled { bin_dir } => match language {
                Language::Chinese => format!(
                    "已随应用默认安装 Coreutils {COREUTILS_VERSION}（{}）",
                    bin_dir.display()
                ),
                Language::English => format!(
                    "Bundled Coreutils {COREUTILS_VERSION} installed ({})",
                    bin_dir.display()
                ),
            },
            Self::SystemInstalled { path } => match language {
                Language::Chinese => format!("已检测到系统级 Coreutils（{}）", path.display()),
                Language::English => {
                    format!("System Coreutils detected ({})", path.display())
                }
            },
            Self::NotInstalled => match language {
                Language::Chinese => {
                    "未检测到 Coreutils；请点击“安装或修复快捷方式”完成默认部署".to_string()
                }
                Language::English => {
                    "Coreutils not installed; click \"Install or repair shortcuts\" to deploy"
                        .to_string()
                }
            },
        }
    }
}

fn dir_has_coreutils_bin(bin_dir: &Path) -> bool {
    if !bin_dir.is_dir() {
        return false;
    }
    if bin_dir.join("coreutils-manager.exe").is_file() {
        return true;
    }
    let has_ls = bin_dir.join("ls.exe").is_file();
    let parent_has_exe = bin_dir
        .parent()
        .is_some_and(|parent| parent.join(COREUTILS_EXE_NAME).is_file());
    has_ls && parent_has_exe
}

/// Pure helper that determines Coreutils installation status given the app install directory,
/// an optional system-wide `coreutils\bin` directory, and an optional `PATH` value.
pub fn detect_coreutils_in_dirs(
    install_dir: &Path,
    system_bin_dir: Option<&Path>,
    path_var: Option<&str>,
) -> CoreutilsStatus {
    let bundled_dir = install_dir.join(COREUTILS_DIR_NAME);
    let bundled_bin = bundled_dir.join(COREUTILS_BIN_DIR);
    if dir_has_coreutils_bin(&bundled_bin) || bundled_dir.join(COREUTILS_EXE_NAME).is_file() {
        return CoreutilsStatus::BundledInstalled {
            bin_dir: bundled_bin,
        };
    }

    if let Some(sys_bin) = system_bin_dir {
        if dir_has_coreutils_bin(sys_bin)
            || sys_bin
                .parent()
                .is_some_and(|parent| parent.join(COREUTILS_EXE_NAME).is_file())
        {
            return CoreutilsStatus::SystemInstalled {
                path: sys_bin.to_path_buf(),
            };
        }
    }

    if let Some(raw_path) = path_var {
        let separator = if cfg!(windows) || raw_path.contains(';') {
            ';'
        } else {
            ':'
        };
        for entry in raw_path
            .split(separator)
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            let dir = Path::new(entry);
            if dir_has_coreutils_bin(dir) {
                return CoreutilsStatus::SystemInstalled {
                    path: dir.to_path_buf(),
                };
            }
        }
    }

    CoreutilsStatus::NotInstalled
}

#[cfg(windows)]
fn system_coreutils_bin_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .map(|root| root.join(COREUTILS_DIR_NAME).join(COREUTILS_BIN_DIR))
}

/// Returns `true` when system-wide Microsoft Coreutils is already installed under `%ProgramFiles%\coreutils`.
#[cfg(windows)]
pub fn is_system_coreutils_installed() -> bool {
    if let Some(bin_dir) = system_coreutils_bin_dir() {
        return dir_has_coreutils_bin(&bin_dir)
            || bin_dir
                .parent()
                .is_some_and(|parent| parent.join(COREUTILS_EXE_NAME).is_file());
    }
    false
}

pub fn detect_coreutils_status(install_dir: &Path) -> CoreutilsStatus {
    #[cfg(windows)]
    {
        let sys_bin = system_coreutils_bin_dir();
        let path_var = std::env::var("PATH").ok();
        detect_coreutils_in_dirs(install_dir, sys_bin.as_deref(), path_var.as_deref())
    }
    #[cfg(not(windows))]
    {
        let _ = install_dir;
        CoreutilsStatus::NotInstalled
    }
}

#[cfg(windows)]
fn probe_powershell_exe(executable: &Path) -> Option<SemVer> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let output = std::process::Command::new(executable)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$PSVersionTable.PSVersion.ToString()",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_powershell_version(&stdout)
}

pub fn detect_powershell_info() -> PowerShellInfo {
    #[cfg(windows)]
    {
        let mut pwsh_version = probe_powershell_exe(Path::new("pwsh.exe"));
        if pwsh_version.is_none() {
            if let Some(program_files) = std::env::var_os("ProgramFiles") {
                let candidate = PathBuf::from(program_files)
                    .join("PowerShell")
                    .join("7")
                    .join("pwsh.exe");
                if candidate.is_file() {
                    pwsh_version = probe_powershell_exe(&candidate);
                }
            }
        }
        let win_ps_version = if pwsh_version.is_none() {
            probe_powershell_exe(Path::new("powershell.exe"))
        } else {
            None
        };
        PowerShellInfo::classify(pwsh_version, win_ps_version)
    }
    #[cfg(not(windows))]
    {
        PowerShellInfo::not_detected()
    }
}

/// On Windows, prepend the bundled `coreutils\bin` directory to this process's `PATH`
/// so child commands spawned by the app prefer bundled GNU-style utilities.
pub fn prepend_bundled_coreutils_to_process_path() {
    #[cfg(windows)]
    {
        let mut candidates = Vec::new();
        if let Ok(current_exe) = std::env::current_exe() {
            if let Some(parent) = current_exe.parent() {
                candidates.push(parent.join(COREUTILS_DIR_NAME).join(COREUTILS_BIN_DIR));
            }
        }
        if let Ok(info) = super::InstallInfo::new() {
            candidates.push(
                info.install_dir
                    .join(COREUTILS_DIR_NAME)
                    .join(COREUTILS_BIN_DIR),
            );
        }

        let Some(bin_dir) = candidates
            .into_iter()
            .find(|dir| dir_has_coreutils_bin(dir))
        else {
            return;
        };

        let current_path = std::env::var_os("PATH").unwrap_or_default();
        let existing: Vec<PathBuf> = std::env::split_paths(&current_path).collect();
        let bin_str = bin_dir.to_string_lossy().into_owned();
        if existing
            .first()
            .is_some_and(|first| first.to_string_lossy().eq_ignore_ascii_case(&bin_str))
        {
            return;
        }
        let mut updated = Vec::with_capacity(existing.len() + 1);
        updated.push(bin_dir);
        for entry in existing {
            if !entry.to_string_lossy().eq_ignore_ascii_case(&bin_str) {
                updated.push(entry);
            }
        }
        if let Ok(joined) = std::env::join_paths(updated) {
            // SAFETY: Called once during single-threaded startup in `main()` before spawning workers.
            unsafe { std::env::set_var("PATH", joined) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_preview_powershell_versions() {
        assert_eq!(
            parse_powershell_version("5.1.22621.4391\r\n"),
            Some(SemVer::new(5, 1, 22621))
        );
        assert_eq!(
            parse_powershell_version("7.4.6"),
            Some(SemVer::new(7, 4, 6))
        );
        assert_eq!(
            parse_powershell_version("7.5.1\n"),
            Some(SemVer::new(7, 5, 1))
        );
        assert_eq!(
            parse_powershell_version("7.6.0-preview.2"),
            Some(SemVer::new(7, 6, 0))
        );
        assert_eq!(parse_powershell_version("8.0"), Some(SemVer::new(8, 0, 0)));
        assert_eq!(parse_powershell_version(""), None);
        assert_eq!(parse_powershell_version("invalid.version"), None);
    }

    #[test]
    fn classifies_powershell_versions_and_upgrade_hints() {
        let legacy = PowerShellInfo::classify(None, Some(SemVer::new(5, 1, 22621)));
        assert_eq!(
            legacy.kind,
            PowerShellStatusKind::LegacyWindowsPowerShellOnly
        );
        assert!(legacy.needs_upgrade_notice());
        assert_eq!(legacy.upgrade_command(), PWSH_WINGET_INSTALL_CMD);
        assert!(legacy
            .banner_message(Language::Chinese)
            .unwrap()
            .contains("5.1.22621"));
        assert!(legacy
            .banner_message(Language::English)
            .unwrap()
            .contains("PowerShell 7"));

        let pwsh_73 = PowerShellInfo::classify(Some(SemVer::new(7, 3, 12)), None);
        assert_eq!(pwsh_73.kind, PowerShellStatusKind::OutdatedPwsh7);
        assert!(pwsh_73.needs_upgrade_notice());
        assert_eq!(pwsh_73.upgrade_command(), PWSH_WINGET_UPGRADE_CMD);
        assert!(pwsh_73
            .banner_message(Language::Chinese)
            .unwrap()
            .contains("7.4+"));

        let pwsh_74 = PowerShellInfo::classify(Some(SemVer::new(7, 4, 6)), None);
        assert_eq!(pwsh_74.kind, PowerShellStatusKind::OutdatedPwsh7);
        assert!(pwsh_74.needs_upgrade_notice());
        assert!(pwsh_74
            .banner_message(Language::English)
            .unwrap()
            .contains("7.6+"));

        let pwsh_76 = PowerShellInfo::classify(Some(SemVer::new(7, 6, 0)), None);
        assert_eq!(pwsh_76.kind, PowerShellStatusKind::UpToDate);
        assert!(!pwsh_76.needs_upgrade_notice());
        assert!(pwsh_76.banner_message(Language::Chinese).is_none());
        assert!(pwsh_76.cli_upgrade_hint().is_none());

        let pwsh_80 = PowerShellInfo::classify(Some(SemVer::new(8, 0, 0)), None);
        assert_eq!(pwsh_80.kind, PowerShellStatusKind::UpToDate);
        assert!(!pwsh_80.needs_upgrade_notice());

        let none = PowerShellInfo::not_detected();
        assert_eq!(none.kind, PowerShellStatusKind::NotDetected);
        assert!(!none.needs_upgrade_notice());
        assert!(none.banner_message(Language::English).is_none());
    }

    #[test]
    fn detects_bundled_system_and_missing_coreutils() {
        let temp = tempfile::tempdir().unwrap();
        let install_dir = temp.path().join("app");
        let system_bin = temp.path().join("ProgramFiles/coreutils/bin");
        std::fs::create_dir_all(&install_dir).unwrap();

        assert_eq!(
            detect_coreutils_in_dirs(&install_dir, Some(&system_bin), None),
            CoreutilsStatus::NotInstalled
        );

        std::fs::create_dir_all(&system_bin).unwrap();
        std::fs::write(system_bin.join("coreutils-manager.exe"), b"mgr").unwrap();
        assert_eq!(
            detect_coreutils_in_dirs(&install_dir, Some(&system_bin), None),
            CoreutilsStatus::SystemInstalled {
                path: system_bin.clone()
            }
        );

        let bundled_bin = install_dir.join(COREUTILS_DIR_NAME).join(COREUTILS_BIN_DIR);
        std::fs::create_dir_all(&bundled_bin).unwrap();
        std::fs::write(
            install_dir
                .join(COREUTILS_DIR_NAME)
                .join(COREUTILS_EXE_NAME),
            b"exe",
        )
        .unwrap();
        std::fs::write(bundled_bin.join("ls.exe"), b"ls").unwrap();
        assert_eq!(
            detect_coreutils_in_dirs(&install_dir, Some(&system_bin), None),
            CoreutilsStatus::BundledInstalled {
                bin_dir: bundled_bin
            }
        );
    }
}
