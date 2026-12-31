#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use crate::i18n::Language;
use std::path::{Path, PathBuf};

pub const COREUTILS_DIR_NAME: &str = "coreutils";
pub const COREUTILS_EXE_NAME: &str = "coreutils.exe";
pub const COREUTILS_BIN_DIR: &str = "bin";
pub const COREUTILS_VERSION: &str = "2026.9.3";
pub const COREUTILS_REPO_URL: &str = "https://github.com/microsoft/coreutils";

/// Localized status summary for the built-in zero-PowerShell Agent Shell runtime.
pub fn agent_shell_runtime_summary(language: Language) -> &'static str {
    match language {
        Language::Chinese => {
            "内置纯 Rust Bash (brush-core) + Direct argv 直连进程引擎（零系统 PowerShell 依赖）"
        }
        Language::English => {
            "Built-in pure-Rust Bash (brush-core) + Direct argv engine (zero PowerShell dependency)"
        }
    }
}

/// Normalizes a Windows `PATH` entry for case-insensitive comparison without expanding `%VAR%`.
pub fn normalize_win_path_entry(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    let mut normalized = trimmed.replace('/', "\\");
    while normalized.len() > 3 && normalized.ends_with('\\') {
        normalized.pop();
    }
    normalized.to_ascii_lowercase()
}

/// Appends `dir` to a `;`-separated Windows `PATH` value if not already present (case-insensitive),
/// preserving original entries and unexpanded `%VAR%` tokens verbatim. Returns `None` when unchanged.
pub fn add_entry_to_win_path_list(existing: &str, dir: &str) -> Option<String> {
    let clean_dir = dir.trim().trim_matches('"').trim();
    let target_norm = normalize_win_path_entry(clean_dir);
    if target_norm.is_empty() {
        return None;
    }
    let mut entries: Vec<&str> = existing
        .split(';')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .collect();
    if entries
        .iter()
        .any(|entry| normalize_win_path_entry(entry) == target_norm)
    {
        return None;
    }
    entries.push(clean_dir);
    Some(entries.join(";"))
}

/// Removes `dir` from a `;`-separated Windows `PATH` value (case-insensitive, trailing `\` agnostic),
/// preserving all other entries and `%VAR%` tokens verbatim. Returns `None` when unchanged.
pub fn remove_entry_from_win_path_list(existing: &str, dir: &str) -> Option<String> {
    let target_norm = normalize_win_path_entry(dir);
    if target_norm.is_empty() {
        return None;
    }
    let mut removed = false;
    let kept: Vec<&str> = existing
        .split(';')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .filter(|entry| {
            let matches = normalize_win_path_entry(entry) == target_norm;
            if matches {
                removed = true;
            }
            !matches
        })
        .collect();
    removed.then(|| kept.join(";"))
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
                    "已随应用默认安装 Coreutils {COREUTILS_VERSION}（{}；仅对内置 Agent Shell 进程生效，不修改全局用户 PATH）",
                    bin_dir.display()
                ),
                Language::English => format!(
                    "Bundled Coreutils {COREUTILS_VERSION} installed ({}) — injected into the Agent Shell process PATH only, not the global user PATH",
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

/// On Windows, prepend the bundled `coreutils\bin` directory to this process's `PATH`
/// so child commands spawned by the app prefer bundled GNU-style utilities, and ensure
/// bundled portable MinGit or standard host Git installations are discoverable on `PATH`.
pub fn prepend_bundled_coreutils_to_process_path() {
    let mut extra_install_dirs = Vec::new();
    if let Ok(info) = super::InstallInfo::new() {
        extra_install_dirs.push(info.install_dir.clone());
    }
    #[cfg(windows)]
    {
        let mut candidates = Vec::new();
        if let Ok(current_exe) = std::env::current_exe() {
            if let Some(parent) = current_exe.parent() {
                candidates.push(parent.join(COREUTILS_DIR_NAME).join(COREUTILS_BIN_DIR));
            }
        }
        for dir in &extra_install_dirs {
            candidates.push(dir.join(COREUTILS_DIR_NAME).join(COREUTILS_BIN_DIR));
        }

        if let Some(bin_dir) = candidates
            .into_iter()
            .find(|dir| dir_has_coreutils_bin(dir))
        {
            let current_path = std::env::var_os("PATH").unwrap_or_default();
            let existing: Vec<PathBuf> = std::env::split_paths(&current_path).collect();
            let bin_str = bin_dir.to_string_lossy().into_owned();
            let already_first = existing
                .first()
                .is_some_and(|first| first.to_string_lossy().eq_ignore_ascii_case(&bin_str));
            if !already_first {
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
    }
    let _ = cnx_protocol::git_env::ensure_host_git_in_process_path(&extra_install_dirs);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win_path_list_add_and_remove_preserve_unexpanded_tokens_and_case_insensitivity() {
        let base = r"%USERPROFILE%\.cargo\bin;C:\Windows\System32";
        let target = r"C:\Users\Alice\AppData\Local\Programs\Codex Native";
        let added = add_entry_to_win_path_list(base, target).unwrap();
        assert_eq!(
            added,
            r"%USERPROFILE%\.cargo\bin;C:\Windows\System32;C:\Users\Alice\AppData\Local\Programs\Codex Native"
        );

        // Idempotent under different case and trailing slash
        assert!(add_entry_to_win_path_list(
            &added,
            r"c:\users\alice\appdata\local\programs\codex native\"
        )
        .is_none());

        let removed = remove_entry_from_win_path_list(
            &added,
            r"c:\USERS\alice\AppData\Local\Programs\Codex Native\",
        )
        .unwrap();
        assert_eq!(removed, base);
        assert!(remove_entry_from_win_path_list(&removed, target).is_none());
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
