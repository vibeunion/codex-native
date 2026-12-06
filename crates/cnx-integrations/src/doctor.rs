use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorCheckStatus {
    Ok,
    Warn,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorCheckItem {
    pub id: String,
    pub label: String,
    pub status: DoctorCheckStatus,
    pub detail: String,
    #[serde(default)]
    pub remediation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub items: Vec<DoctorCheckItem>,
    pub cache_bytes: u64,
    pub cache_files: usize,
    pub ok_count: usize,
    pub warn_count: usize,
    pub error_count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheCleanupResult {
    pub removed_files: usize,
    pub reclaimed_bytes: u64,
}

fn check_binary_version(bin: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    let output = crate::worktree::run_cmd_bounded(
        &mut cmd,
        bin,
        None,
        Duration::from_secs(5),
        32 * 1024,
        32 * 1024,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let line = if !stdout.is_empty() {
        stdout.lines().next().unwrap_or("").trim().to_string()
    } else {
        stderr.lines().next().unwrap_or("").trim().to_string()
    };
    if line.is_empty() {
        Some("available".to_string())
    } else {
        Some(line)
    }
}

fn dir_stats_recursive(dir: &Path) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut files = 0usize;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_dir() {
                let (b, f) = dir_stats_recursive(&path);
                bytes = bytes.saturating_add(b);
                files = files.saturating_add(f);
            } else if meta.is_file() {
                bytes = bytes.saturating_add(meta.len());
                files = files.saturating_add(1);
            }
        }
    }
    (bytes, files)
}

fn collect_cache_dirs(data_dir: &Path) -> Vec<PathBuf> {
    [
        "docs_cache",
        "doc_cache",
        "web_cache",
        "tmp",
        "checkpoints",
        "screenshots",
    ]
    .into_iter()
    .map(|name| data_dir.join(name))
    .collect()
}

pub fn measure_managed_cache_dir(data_dir: &Path) -> (u64, usize) {
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    for dir in collect_cache_dirs(data_dir) {
        if dir.exists() {
            let (b, f) = dir_stats_recursive(&dir);
            total_bytes = total_bytes.saturating_add(b);
            total_files = total_files.saturating_add(f);
        }
    }
    (total_bytes, total_files)
}

pub fn cleanup_managed_caches(
    data_dir: &Path,
    max_age_days: u64,
) -> anyhow::Result<CacheCleanupResult> {
    let mut result = CacheCleanupResult::default();
    let cutoff =
        SystemTime::now().checked_sub(Duration::from_secs(max_age_days.saturating_mul(86_400)));
    for dir in collect_cache_dirs(data_dir) {
        if !dir.exists() {
            continue;
        }
        cleanup_dir_entries(&dir, cutoff, max_age_days == 0, &mut result)?;
    }
    Ok(result)
}

fn cleanup_dir_entries(
    dir: &Path,
    cutoff: Option<SystemTime>,
    remove_all: bool,
    result: &mut CacheCleanupResult,
) -> anyhow::Result<()> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            cleanup_dir_entries(&path, cutoff, remove_all, result)?;
            let _ = std::fs::remove_dir(&path);
        } else if meta.is_file() {
            let should_remove = if remove_all {
                true
            } else if let (Some(limit), Ok(modified)) = (cutoff, meta.modified()) {
                modified <= limit
            } else {
                false
            };
            if should_remove {
                let len = meta.len();
                if std::fs::remove_file(&path).is_ok() {
                    result.removed_files = result.removed_files.saturating_add(1);
                    result.reclaimed_bytes = result.reclaimed_bytes.saturating_add(len);
                }
            }
        }
    }
    Ok(())
}

pub fn run_environment_doctor(
    workspace: Option<&Path>,
    credential_status: Option<String>,
) -> DoctorReport {
    let mut items = Vec::new();

    // 1. OS & Sandbox backend
    let sandbox_summary =
        cnx_sandbox::sandbox_status_summary(cnx_sandbox::sandbox::SandboxConfig::default(), false);
    let sandbox_status = if sandbox_summary.to_ascii_lowercase().contains("unavailable")
        || sandbox_summary.to_ascii_lowercase().contains("none")
    {
        DoctorCheckStatus::Warn
    } else {
        DoctorCheckStatus::Ok
    };
    items.push(DoctorCheckItem {
        id: "sandbox".to_string(),
        label: "Sandbox Runtime".to_string(),
        status: sandbox_status,
        detail: sandbox_summary,
        remediation: if sandbox_status == DoctorCheckStatus::Warn {
            Some(
                "Verify macOS sandbox-exec, Linux bwrap, or Docker fallback is available."
                    .to_string(),
            )
        } else {
            None
        },
    });

    // 2. Git CLI
    match check_binary_version("git", &["--version"]) {
        Some(ver) => items.push(DoctorCheckItem {
            id: "git".to_string(),
            label: "Git CLI".to_string(),
            status: DoctorCheckStatus::Ok,
            detail: ver,
            remediation: None,
        }),
        None => items.push(DoctorCheckItem {
            id: "git".to_string(),
            label: "Git CLI".to_string(),
            status: DoctorCheckStatus::Error,
            detail: "git not found on PATH".to_string(),
            remediation: Some("Install Git and ensure `git` is in PATH.".to_string()),
        }),
    }

    // 3. GitHub CLI & auth
    match check_binary_version("gh", &["--version"]) {
        Some(ver) => {
            let mut gh_cmd = Command::new("gh");
            gh_cmd.args(["auth", "status"]);
            let auth_ok = crate::worktree::run_cmd_bounded(
                &mut gh_cmd,
                "gh auth status",
                None,
                Duration::from_secs(8),
                32 * 1024,
                32 * 1024,
            )
            .map(|o| o.status.success())
            .unwrap_or(false);
            items.push(DoctorCheckItem {
                id: "gh".to_string(),
                label: "GitHub CLI (gh)".to_string(),
                status: if auth_ok {
                    DoctorCheckStatus::Ok
                } else {
                    DoctorCheckStatus::Warn
                },
                detail: if auth_ok {
                    format!("{ver} (authenticated)")
                } else {
                    format!("{ver} (not authenticated)")
                },
                remediation: if auth_ok {
                    None
                } else {
                    Some("Run `gh auth login` to enable PR/Issue/CI actions.".to_string())
                },
            });
        }
        None => items.push(DoctorCheckItem {
            id: "gh".to_string(),
            label: "GitHub CLI (gh)".to_string(),
            status: DoctorCheckStatus::Warn,
            detail: "gh not found on PATH".to_string(),
            remediation: Some(
                "Install GitHub CLI (`brew install gh`) for GitHub integrations.".to_string(),
            ),
        }),
    }

    // 4. Optional local tools (rg, node)
    let rg_detail = check_binary_version("rg", &["--version"]);
    items.push(DoctorCheckItem {
        id: "ripgrep".to_string(),
        label: "ripgrep (rg)".to_string(),
        status: if rg_detail.is_some() {
            DoctorCheckStatus::Ok
        } else {
            DoctorCheckStatus::Warn
        },
        detail: rg_detail
            .unwrap_or_else(|| "rg not found (using built-in grep fallback)".to_string()),
        remediation: None,
    });

    // 5. Credentials / Keychain
    let cred_detail = credential_status.unwrap_or_else(|| {
        let store = cnx_providers::auth::CredentialStore::new(
            cnx_providers::auth::CredentialStore::default_path(),
        );
        store.protection_status().label_en().to_string()
    });
    let cred_warn = cred_detail.to_ascii_lowercase().contains("fallback")
        || cred_detail.to_ascii_lowercase().contains("0600")
        || cred_detail.to_ascii_lowercase().contains("plaintext")
        || cred_detail.to_ascii_lowercase().contains("failed");
    items.push(DoctorCheckItem {
        id: "credentials".to_string(),
        label: "Credential Protection".to_string(),
        status: if cred_warn {
            DoctorCheckStatus::Warn
        } else {
            DoctorCheckStatus::Ok
        },
        detail: cred_detail,
        remediation: if cred_warn {
            Some("Migrate credentials to OS Keychain in Settings -> Security.".to_string())
        } else {
            None
        },
    });

    // 6. Managed data dir, caches & workspace
    let data_dir =
        cnx_protocol::paths::default_managed_data_dir().unwrap_or_else(std::env::temp_dir);
    let data_writable = std::fs::create_dir_all(&data_dir).is_ok();
    let (cache_bytes, cache_files) = measure_managed_cache_dir(&data_dir);
    items.push(DoctorCheckItem {
        id: "storage".to_string(),
        label: "Managed Data & Cache".to_string(),
        status: if data_writable {
            DoctorCheckStatus::Ok
        } else {
            DoctorCheckStatus::Error
        },
        detail: format!(
            "{} ({} files, {:.2} MB cached)",
            data_dir.display(),
            cache_files,
            cache_bytes as f64 / (1024.0 * 1024.0)
        ),
        remediation: if data_writable {
            None
        } else {
            Some("Check write permissions for the managed Codex data directory.".to_string())
        },
    });

    if let Some(ws) = workspace {
        let is_git = ws.join(".git").exists() || {
            let mut git_cmd = Command::new("git");
            git_cmd.args([
                "-C",
                &ws.to_string_lossy(),
                "rev-parse",
                "--is-inside-work-tree",
            ]);
            crate::worktree::run_cmd_bounded(
                &mut git_cmd,
                "git rev-parse",
                None,
                Duration::from_secs(5),
                32 * 1024,
                32 * 1024,
            )
            .map(|o| o.status.success())
            .unwrap_or(false)
        };
        items.push(DoctorCheckItem {
            id: "workspace".to_string(),
            label: "Active Workspace".to_string(),
            status: if ws.exists() && is_git {
                DoctorCheckStatus::Ok
            } else if ws.exists() {
                DoctorCheckStatus::Warn
            } else {
                DoctorCheckStatus::Error
            },
            detail: format!(
                "{} ({})",
                ws.display(),
                if !ws.exists() {
                    "missing"
                } else if is_git {
                    "Git repository"
                } else {
                    "not a Git repo"
                }
            ),
            remediation: None,
        });
    }

    let ok_count = items
        .iter()
        .filter(|i| i.status == DoctorCheckStatus::Ok)
        .count();
    let warn_count = items
        .iter()
        .filter(|i| i.status == DoctorCheckStatus::Warn)
        .count();
    let error_count = items
        .iter()
        .filter(|i| i.status == DoctorCheckStatus::Error)
        .count();

    DoctorReport {
        items,
        cache_bytes,
        cache_files,
        ok_count,
        warn_count,
        error_count,
    }
}

pub fn format_doctor_markdown(report: &DoctorReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "### Environment Doctor ({} OK, {} warnings, {} errors)\n\n",
        report.ok_count, report.warn_count, report.error_count
    ));
    for item in &report.items {
        let icon = match item.status {
            DoctorCheckStatus::Ok => "[OK]",
            DoctorCheckStatus::Warn => "[WARN]",
            DoctorCheckStatus::Error => "[ERR]",
        };
        out.push_str(&format!("- **{icon} {}**: {}\n", item.label, item.detail));
        if let Some(rem) = &item.remediation {
            out.push_str(&format!("  - Remediation: {rem}\n"));
        }
    }
    out.push_str(&format!(
        "\nManaged caches: {} files ({:.2} MB). Use Settings -> Security & Environment or `cnx-cli doctor --clean` to prune old caches.",
        report.cache_files,
        report.cache_bytes as f64 / (1024.0 * 1024.0)
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_report_and_cache_cleanup_work_in_temp_dir() {
        let dir = tempfile::tempdir().unwrap();
        let cache_sub = dir.path().join("doc_cache");
        std::fs::create_dir_all(&cache_sub).unwrap();
        std::fs::write(cache_sub.join("sample.bin"), vec![42u8; 2048]).unwrap();

        let (bytes, files) = measure_managed_cache_dir(dir.path());
        assert_eq!(bytes, 2048);
        assert_eq!(files, 1);

        let cleaned = cleanup_managed_caches(dir.path(), 0).unwrap();
        assert_eq!(cleaned.removed_files, 1);
        assert_eq!(cleaned.reclaimed_bytes, 2048);

        let (after_bytes, after_files) = measure_managed_cache_dir(dir.path());
        assert_eq!(after_bytes, 0);
        assert_eq!(after_files, 0);

        let report = run_environment_doctor(Some(dir.path()), Some("Keychain Active".to_string()));
        assert!(!report.items.is_empty());
        let md = format_doctor_markdown(&report);
        assert!(md.contains("Environment Doctor"));
        assert!(md.contains("Keychain Active"));
    }
}
