use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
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

#[derive(Clone, Debug, Default)]
pub struct RemoteDoctorInput {
    pub remote_config: Option<crate::remote_control::RemoteControlConfig>,
    pub gateway_listening_addr: Option<SocketAddr>,
    pub paired_device_count: Option<usize>,
    pub keep_awake_active: Option<bool>,
    pub relay_snapshot: Option<crate::remote_control::RelayClientSnapshot>,
    pub whisper_cli_path: Option<PathBuf>,
    pub whisper_model_path: Option<PathBuf>,
    pub direct_remote: Option<cnx_sandbox::ssh_bridge::DirectRemoteConfig>,
}

fn command_in_path(bin: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let cand = dir.join(bin);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn resolve_whisper_cli(explicit: Option<&Path>) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(p) = explicit {
        let s = p.to_string_lossy();
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            if p.is_absolute() || trimmed.contains('/') || trimmed.contains('\\') {
                candidates.push(p.to_path_buf());
            } else if let Some(found) = command_in_path(trimmed) {
                candidates.push(found);
            }
        }
    }
    if let Ok(env_bin) = std::env::var("WHISPER_CLI_PATH") {
        if !env_bin.trim().is_empty() {
            candidates.push(PathBuf::from(env_bin.trim()));
        }
    }
    if let Some(p) = command_in_path("whisper-cli") {
        candidates.push(p);
    }
    for fixed in [
        "/opt/homebrew/bin/whisper-cli",
        "/usr/local/bin/whisper-cli",
    ] {
        candidates.push(PathBuf::from(fixed));
    }
    if let Some(home) = cnx_protocol::paths::user_home_dir() {
        candidates.push(home.join(".codex-native/bin/whisper-cli"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn resolve_whisper_model(explicit: Option<&Path>) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(p) = explicit {
        if !p.as_os_str().is_empty() {
            candidates.push(p.to_path_buf());
        }
    }
    if let Ok(env_model) = std::env::var("WHISPER_MODEL_PATH") {
        if !env_model.trim().is_empty() {
            candidates.push(PathBuf::from(env_model.trim()));
        }
    }
    if let Some(data_dir) = cnx_protocol::paths::default_managed_data_dir() {
        let models_dir = data_dir.join("models");
        if let Ok(entries) = std::fs::read_dir(&models_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) == Some("bin") && p.is_file() {
                    candidates.push(p);
                }
            }
        }
    }
    if let Some(home) = cnx_protocol::paths::user_home_dir() {
        candidates
            .push(home.join("Library/Application Support/Codex Native/models/ggml-small-q5_1.bin"));
        candidates
            .push(home.join("Library/Application Support/Codex Native/models/ggml-base-q5_1.bin"));
        candidates.push(home.join(".cache/whisper/ggml-small-q5_1.bin"));
        candidates.push(home.join(".cache/whisper/ggml-base-q5_1.bin"));
        candidates.push(home.join(".cache/whisper/ggml-base.bin"));
    }
    candidates.push(PathBuf::from(
        "/opt/homebrew/share/whisper.cpp/models/ggml-small-q5_1.bin",
    ));
    candidates.push(PathBuf::from(
        "/opt/homebrew/share/whisper.cpp/models/ggml-base-q5_1.bin",
    ));
    candidates.push(PathBuf::from(
        "/opt/homebrew/share/whisper.cpp/models/ggml-base.bin",
    ));
    candidates.into_iter().find(|p| p.is_file())
}

fn check_binary_version(bin: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cnx_protocol::process::hide_std_console_window(&mut cmd);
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

pub fn build_remote_and_voice_checks(remote: Option<&RemoteDoctorInput>) -> Vec<DoctorCheckItem> {
    let mut out = Vec::new();

    // 1. Offline Whisper CLI + GGML Model + Mobile Audio Transcoder readiness
    let whisper_bin = resolve_whisper_cli(remote.and_then(|r| r.whisper_cli_path.as_deref()));
    let whisper_model = resolve_whisper_model(remote.and_then(|r| r.whisper_model_path.as_deref()));
    let transcoder = if cfg!(target_os = "macos") && Path::new("/usr/bin/afconvert").is_file() {
        Some("afconvert")
    } else if command_in_path("ffmpeg").is_some() {
        Some("ffmpeg")
    } else {
        None
    };

    match (&whisper_bin, &whisper_model, transcoder) {
        (Some(bin), Some(model), Some(conv)) => out.push(DoctorCheckItem {
            id: "voice_whisper".into(),
            label: "Offline Whisper & Mobile Voice Transcode".into(),
            status: DoctorCheckStatus::Ok,
            detail: format!(
                "Ready ({}, model: {}, converter: {conv})",
                bin.display(),
                model
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("ggml.bin")
            ),
            remediation: None,
        }),
        _ => {
            let mut missing = Vec::new();
            if whisper_bin.is_none() {
                missing.push("whisper-cli missing");
            }
            if whisper_model.is_none() {
                missing.push("GGML model missing");
            }
            if transcoder.is_none() {
                missing.push("afconvert/ffmpeg missing");
            }
            out.push(DoctorCheckItem {
                id: "voice_whisper".into(),
                label: "Offline Whisper & Mobile Voice Transcode".into(),
                status: DoctorCheckStatus::Warn,
                detail: missing.join(", "),
                remediation: Some(
                    "Install `whisper-cpp` (`brew install whisper-cpp`) and download a GGML model in Settings -> Voice to enable desktop & plain-HTTP LAN mobile voice transcription."
                        .into(),
                ),
            });
        }
    }

    // 2. Mobile Remote Control Gateway & Paired Device Token Store
    let devices_path = crate::remote_control::default_remote_devices_path();
    let disk_devices_count = std::fs::read_to_string(&devices_path)
        .ok()
        .and_then(|s| {
            serde_json::from_str::<Vec<crate::remote_control::PairedRemoteDevice>>(&s).ok()
        })
        .map(|v| v.len())
        .unwrap_or(0);
    let paired_count = remote
        .and_then(|r| r.paired_device_count)
        .unwrap_or(disk_devices_count);

    #[cfg(unix)]
    let perm_warn = std::fs::metadata(&devices_path).ok().is_some_and(|m| {
        use std::os::unix::fs::PermissionsExt as _;
        (m.permissions().mode() & 0o077) != 0
    });
    #[cfg(not(unix))]
    let perm_warn = false;

    if let Some(cfg) = remote.and_then(|r| r.remote_config.as_ref()) {
        if cfg.enabled {
            let urls = cfg.reachable_urls();
            let qr_base = urls.preferred_qr_base_url();
            let listen_opt = remote.and_then(|r| r.gateway_listening_addr);
            let relay_opt = remote.and_then(|r| r.relay_snapshot.as_ref());
            let relay_billing_warn = relay_opt.is_some_and(|s| {
                s.state.needs_billing_action()
                    || s.state == crate::remote_control::RelayConnectionState::AuthFailed
            });
            let no_external_reachability = urls.lan_url.is_none()
                && urls.tailscale_url.is_none()
                && urls.custom_url.is_none()
                && !cfg.relay_enabled;
            let sleep_tag = if remote.and_then(|r| r.keep_awake_active).unwrap_or(false) {
                "sleep-guard active"
            } else {
                "sleep-guard auto-on-run"
            };
            let relay_tag = if cfg.relay_enabled {
                match relay_opt {
                    Some(rs) => format!(" · Relay {}", rs.state.label_zh()),
                    None => " · Relay enabled".into(),
                }
            } else {
                String::new()
            };
            let (status, remediation) = if listen_opt.is_none() {
                (
                    DoctorCheckStatus::Warn,
                    Some(format!(
                        "Gateway enabled on port {} but not bound yet; verify port availability in Settings -> Remote Control.",
                        cfg.bind_port
                    )),
                )
            } else if perm_warn {
                (
                    DoctorCheckStatus::Warn,
                    Some(format!(
                        "Restrict permissions on {} (`chmod 600`).",
                        devices_path.display()
                    )),
                )
            } else if relay_billing_warn {
                (
                    DoctorCheckStatus::Warn,
                    Some(
                        relay_opt
                            .and_then(|r| r.last_error.clone())
                            .unwrap_or_else(|| {
                                "Renew or upgrade your Pro Cloud Relay cnxp_ license in Settings -> Remote Control."
                                    .into()
                            }),
                    ),
                )
            } else if no_external_reachability {
                (
                    DoctorCheckStatus::Warn,
                    Some(
                        "No active LAN/Tailscale IP detected; connect to Wi-Fi/Tailscale, enable Pro Cloud Relay, or fill in Custom Domain in Settings -> Remote Control."
                            .into(),
                    ),
                )
            } else {
                (DoctorCheckStatus::Ok, None)
            };
            let listen_str = listen_opt
                .map(|a| a.to_string())
                .unwrap_or_else(|| "pending-bind".into());
            out.push(DoctorCheckItem {
                id: "remote_control".into(),
                label: "Mobile Remote Control Gateway".into(),
                status,
                detail: format!(
                    "Listening {listen_str} · QR base {qr_base}{relay_tag} · {paired_count} paired device(s) · {sleep_tag}"
                ),
                remediation,
            });
        } else {
            out.push(DoctorCheckItem {
                id: "remote_control".into(),
                label: "Mobile Remote Control Gateway".into(),
                status: if perm_warn {
                    DoctorCheckStatus::Warn
                } else {
                    DoctorCheckStatus::Ok
                },
                detail: format!("Disabled ({paired_count} paired device token(s) stored)"),
                remediation: perm_warn.then(|| {
                    format!(
                        "Restrict permissions on {} (`chmod 600`).",
                        devices_path.display()
                    )
                }),
            });
        }
    } else if devices_path.exists() {
        out.push(DoctorCheckItem {
            id: "remote_control".into(),
            label: "Mobile Remote Control Store".into(),
            status: if perm_warn {
                DoctorCheckStatus::Warn
            } else {
                DoctorCheckStatus::Ok
            },
            detail: format!(
                "{paired_count} paired device(s) in {}",
                devices_path.display()
            ),
            remediation: perm_warn.then(|| {
                format!(
                    "Restrict permissions on {} (`chmod 600`).",
                    devices_path.display()
                )
            }),
        });
    }

    // 3. Direct SSH / Docker Bridge & ControlMaster Socket Directory
    if let Some(dr) = remote
        .and_then(|r| r.direct_remote.as_ref())
        .filter(|d| d.enabled)
    {
        let is_ssh = dr.mode == cnx_sandbox::ssh_bridge::DirectRemoteMode::Ssh;
        let bin_name = if is_ssh { "ssh" } else { "docker" };
        let ver = if is_ssh {
            check_binary_version("ssh", &["-V"])
        } else {
            check_binary_version("docker", &["--version"])
        };
        let target_empty = dr.target.trim().is_empty();
        let status = if ver.is_none() {
            DoctorCheckStatus::Error
        } else if target_empty {
            DoctorCheckStatus::Warn
        } else {
            DoctorCheckStatus::Ok
        };
        let mux_tag = if is_ssh && dr.ssh_multiplex {
            "ControlMaster=on"
        } else if is_ssh {
            "ControlMaster=off"
        } else {
            "docker-exec"
        };
        out.push(DoctorCheckItem {
            id: "direct_remote".into(),
            label: "Direct SSH / Container Bridge".into(),
            status,
            detail: format!(
                "{} · target '{}' · {mux_tag}",
                ver.as_deref().unwrap_or("binary missing"),
                if target_empty {
                    "<unset>"
                } else {
                    dr.target.trim()
                }
            ),
            remediation: if ver.is_none() {
                Some(format!("Install `{bin_name}` and ensure it is in PATH."))
            } else if target_empty {
                Some(
                    "Configure a target host or container name in Settings -> Remote Connection."
                        .into(),
                )
            } else {
                None
            },
        });
    }

    out
}

fn format_permission_state_token(
    state: cnx_tools::tools::desktop::PermissionState,
) -> &'static str {
    match state {
        cnx_tools::tools::desktop::PermissionState::Granted => "granted",
        cnx_tools::tools::desktop::PermissionState::Denied => "DENIED",
        cnx_tools::tools::desktop::PermissionState::Unknown => "unknown",
        cnx_tools::tools::desktop::PermissionState::Info => "info",
    }
}

fn format_mcp_approval_mode_token(mode: Option<cnx_mcp::McpToolApprovalMode>) -> &'static str {
    match mode {
        Some(cnx_mcp::McpToolApprovalMode::Approve) => "auto",
        Some(cnx_mcp::McpToolApprovalMode::Prompt) => "prompt",
        Some(cnx_mcp::McpToolApprovalMode::Deny) => "deny",
        None => "default",
    }
}

pub fn build_cua_and_computer_use_checks_with(
    cua_status: &cnx_protocol::cua_env::HostCuaDriverStatus,
    perms_report: &cnx_tools::tools::desktop::DesktopPermissionsReport,
    gemini_home: Option<&Path>,
) -> Vec<DoctorCheckItem> {
    let mut out = Vec::with_capacity(3);

    // 1. Host Cua Driver binary & version check
    let install_cmd = cnx_protocol::cua_env::cua_driver_install_command_for_current_os();
    match cua_status {
        cnx_protocol::cua_env::HostCuaDriverStatus::Installed {
            binary_path,
            version,
        } => out.push(DoctorCheckItem {
            id: "cua_driver".into(),
            label: "Cua Driver Background Engine (cua-driver)".into(),
            status: DoctorCheckStatus::Ok,
            detail: format!("{version} ({})", binary_path.display()),
            remediation: None,
        }),
        cnx_protocol::cua_env::HostCuaDriverStatus::NotInstalled => out.push(DoctorCheckItem {
            id: "cua_driver".into(),
            label: "Cua Driver Background Engine (cua-driver)".into(),
            status: DoctorCheckStatus::Warn,
            detail: format!(
                "not installed (built-in pure-Rust Cua 2.0 engine active; optional host daemon via `{install_cmd}`)"
            ),
            remediation: Some(format!(
                "Optional: run `{install_cmd}` and `cua-driver permissions grant` to mount the external `cua-driver` MCP daemon."
            )),
        }),
    }

    // 2. OS Computer Use permissions (macOS Accessibility & Screen Recording / Windows UIPI & UIAutomation)
    let mut perm_tokens = Vec::new();
    let mut denied_names = Vec::new();
    for item in perms_report.items.iter().filter(|i| i.id != "cua_driver") {
        perm_tokens.push(format!(
            "{}={}",
            item.name_en,
            format_permission_state_token(item.state)
        ));
        if item.state == cnx_tools::tools::desktop::PermissionState::Denied {
            denied_names.push(item.name_en.clone());
        }
    }
    let perm_summary = if perm_tokens.is_empty() {
        "no OS permission probes reported".to_string()
    } else {
        perm_tokens.join(", ")
    };
    let perm_status = if denied_names.is_empty() {
        DoctorCheckStatus::Ok
    } else {
        DoctorCheckStatus::Warn
    };
    let perm_remediation = (!denied_names.is_empty()).then(|| {
        if perms_report.platform.eq_ignore_ascii_case("macos") {
            format!(
                "Grant missing macOS permissions ({}) in System Settings -> Privacy & Security (or run `cua-driver permissions grant`).",
                denied_names.join(", ")
            )
        } else {
            format!(
                "Grant missing Computer Use permissions ({}) in OS privacy settings.",
                denied_names.join(", ")
            )
        }
    });
    out.push(DoctorCheckItem {
        id: "desktop_permissions".into(),
        label: "Computer Use OS Permissions".into(),
        status: perm_status,
        detail: format!(
            "{} [abort: {}] · {perm_summary}",
            perms_report.platform, perms_report.abort_hotkey
        ),
        remediation: perm_remediation,
    });

    // 3. Google Antigravity ~/.gemini MCP config & permission allowlist sync status
    if let Some(gh) = gemini_home {
        let primary_cfg = gh.join("config/mcp_config.json");
        let alt_cfg = gh.join("antigravity/mcp_config.json");
        let cfg_file = if primary_cfg.is_file() {
            Some(primary_cfg)
        } else if alt_cfg.is_file() {
            Some(alt_cfg)
        } else {
            None
        };
        let settings_present = gh.join("antigravity-cli/settings.json").is_file()
            || gh.join("settings.json").is_file();
        let discovered = cnx_mcp::discover_antigravity_mcp_servers(gh);
        let cua_entry = discovered
            .servers
            .iter()
            .find(|s| s.id == "cua-driver" || s.name.eq_ignore_ascii_case("cua-driver"));

        if !discovered.invalid_servers.is_empty() {
            let broken_ids: Vec<&str> = discovered
                .invalid_servers
                .iter()
                .map(|(id, _)| id.as_str())
                .collect();
            out.push(DoctorCheckItem {
                id: "antigravity_mcp".into(),
                label: "Antigravity MCP Sync (~/.gemini)".into(),
                status: DoctorCheckStatus::Warn,
                detail: format!(
                    "{} server(s) discovered in {}, {} isolated by .strict() schema ({})",
                    discovered.servers.len(),
                    gh.display(),
                    discovered.invalid_servers.len(),
                    broken_ids.join(", ")
                ),
                remediation: Some(format!(
                    "Fix invalid MCP server fields in `{}/config/mcp_config.json`.",
                    gh.display()
                )),
            });
        } else if !discovered.servers.is_empty() {
            let server_summaries: Vec<String> = discovered
                .servers
                .iter()
                .map(|s| {
                    format!(
                        "{} (enabled={}, approval={})",
                        s.id,
                        s.enabled,
                        format_mcp_approval_mode_token(s.default_tools_approval_mode)
                    )
                })
                .collect();
            let cua_tag = match cua_entry {
                Some(cua) => format!(
                    "cua-driver synced (approval={}, run_script={})",
                    format_mcp_approval_mode_token(cua.default_tools_approval_mode),
                    format_mcp_approval_mode_token(
                        cua.tool_approval_modes.get("run_script").copied()
                    )
                ),
                None => "cua-driver not listed in ~/.gemini (built-in preset ready)".into(),
            };
            let settings_tag = if settings_present {
                "settings.json permissions synced"
            } else {
                "no settings.json overrides"
            };
            out.push(DoctorCheckItem {
                id: "antigravity_mcp".into(),
                label: "Antigravity MCP Sync (~/.gemini)".into(),
                status: DoctorCheckStatus::Ok,
                detail: format!(
                    "{} server(s) [{}] · {cua_tag} · {settings_tag}",
                    discovered.servers.len(),
                    server_summaries.join(", ")
                ),
                remediation: None,
            });
        } else if cua_status.is_installed() {
            let cfg_hint = cfg_file
                .as_ref()
                .map(|p| format!("empty {}", p.display()))
                .unwrap_or_else(|| format!("{}/config/mcp_config.json not found", gh.display()));
            out.push(DoctorCheckItem {
                id: "antigravity_mcp".into(),
                label: "Antigravity MCP Sync (~/.gemini)".into(),
                status: DoctorCheckStatus::Warn,
                detail: format!(
                    "0 servers synced ({cfg_hint}; host cua-driver is installed but not registered in ~/.gemini)"
                ),
                remediation: Some(
                    "Mount the built-in `cua-driver` preset in Codex Native Settings -> MCP, or register `cua-driver` (`args: [\"mcp\"]`) in `~/.gemini/config/mcp_config.json`."
                        .into(),
                ),
            });
        } else {
            out.push(DoctorCheckItem {
                id: "antigravity_mcp".into(),
                label: "Antigravity MCP Sync (~/.gemini)".into(),
                status: DoctorCheckStatus::Ok,
                detail: format!(
                    "not configured ({}/config/mcp_config.json absent; built-in cua-driver preset ready)",
                    gh.display()
                ),
                remediation: None,
            });
        }
    } else {
        out.push(DoctorCheckItem {
            id: "antigravity_mcp".into(),
            label: "Antigravity MCP Sync (~/.gemini)".into(),
            status: DoctorCheckStatus::Ok,
            detail: "HOME unset (skipped ~/.gemini Antigravity discovery; built-in cua-driver preset ready)"
                .into(),
            remediation: None,
        });
    }

    out
}

pub fn build_cua_and_computer_use_checks(gemini_home: Option<&Path>) -> Vec<DoctorCheckItem> {
    cnx_protocol::cua_env::invalidate_host_cua_driver_status_cache();
    let cua_status = cnx_protocol::cua_env::probe_host_cua_driver_status();
    let perms_report = cnx_tools::tools::desktop::check_permissions();
    let resolved_gemini = gemini_home
        .map(Path::to_path_buf)
        .or_else(|| cnx_protocol::paths::user_home_dir().map(|h| h.join(".gemini")));
    build_cua_and_computer_use_checks_with(&cua_status, &perms_report, resolved_gemini.as_deref())
}

pub fn run_environment_doctor(
    workspace: Option<&Path>,
    credential_status: Option<String>,
) -> DoctorReport {
    run_environment_doctor_full(workspace, credential_status, None)
}

pub fn run_environment_doctor_full(
    workspace: Option<&Path>,
    credential_status: Option<String>,
    remote: Option<RemoteDoctorInput>,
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
    cnx_protocol::git_env::invalidate_host_git_status_cache();
    match cnx_protocol::git_env::probe_host_git_status() {
        cnx_protocol::git_env::HostGitStatus::Installed { version, .. } => {
            items.push(DoctorCheckItem {
                id: "git".to_string(),
                label: "Git CLI".to_string(),
                status: DoctorCheckStatus::Ok,
                detail: version,
                remediation: None,
            })
        }
        cnx_protocol::git_env::HostGitStatus::NotInstalled => items.push(DoctorCheckItem {
            id: "git".to_string(),
            label: "Git CLI".to_string(),
            status: DoctorCheckStatus::Error,
            detail: format!(
                "not installed (install via `{}`)",
                cnx_protocol::git_env::git_install_command_for_current_os()
            ),
            remediation: Some(cnx_protocol::git_env::git_remediation_en()),
        }),
    }

    // 3. GitHub CLI & auth
    match check_binary_version("gh", &["--version"]) {
        Some(ver) => {
            let mut gh_cmd = Command::new("gh");
            cnx_protocol::process::hide_std_console_window(&mut gh_cmd);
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

    // 4. Optional local tools (rg)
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

    // 7. Cua Driver 2.0, OS Computer Use permissions & Antigravity ~/.gemini MCP sync
    items.extend(build_cua_and_computer_use_checks(None));

    // 8. Offline Whisper & Mobile Remote Control / Direct SSH checks
    items.extend(build_remote_and_voice_checks(remote.as_ref()));

    if let Some(ws) = workspace {
        let is_git = ws.join(".git").exists() || {
            let mut git_cmd = Command::new("git");
            cnx_protocol::process::hide_std_console_window(&mut git_cmd);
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
    format_doctor_markdown_localized(report, false)
}

pub fn format_doctor_markdown_localized(report: &DoctorReport, is_zh: bool) -> String {
    let mut out = String::new();
    if is_zh {
        out.push_str(&format!(
            "### 环境健康体检 (/doctor)（{} 项正常，{} 项警告，{} 项异常）\n\n",
            report.ok_count, report.warn_count, report.error_count
        ));
    } else {
        out.push_str(&format!(
            "### Environment Doctor ({} OK, {} warnings, {} errors)\n\n",
            report.ok_count, report.warn_count, report.error_count
        ));
    }
    for item in &report.items {
        let icon = match item.status {
            DoctorCheckStatus::Ok => "[OK]",
            DoctorCheckStatus::Warn => "[WARN]",
            DoctorCheckStatus::Error => "[ERR]",
        };
        let label = if is_zh {
            match item.id.as_str() {
                "cua_driver" => "Cua Driver 后台操控驱动 (cua-driver)",
                "desktop_permissions" => "Computer Use 系统权限 (辅助功能 / 屏幕录制)",
                "antigravity_mcp" => "Antigravity MCP 同步状态 (~/.gemini)",
                _ => item.label.as_str(),
            }
        } else {
            item.label.as_str()
        };
        let is_missing_git = item.id == "git" && item.status != DoctorCheckStatus::Ok;
        let is_missing_cua = item.id == "cua_driver" && item.status != DoctorCheckStatus::Ok;
        let detail = if is_zh && is_missing_git {
            format!(
                "未安装（推荐执行 `{}`）",
                cnx_protocol::git_env::git_install_command_for_current_os()
            )
        } else if is_zh && is_missing_cua {
            format!(
                "未安装宿主二进制（内置纯 Rust Cua 2.0 后台引擎已就绪；可选执行 `{}` 安装外部守护进程）",
                cnx_protocol::cua_env::cua_driver_install_command_for_current_os()
            )
        } else {
            item.detail.clone()
        };
        out.push_str(&format!("- **{icon} {label}**: {detail}\n"));
        let rem = if is_zh && is_missing_git {
            Some(cnx_protocol::git_env::git_remediation_zh())
        } else if is_zh && is_missing_cua {
            Some(format!(
                "可选：执行 `{}` 并运行 `cua-driver permissions grant` 即可挂载外部 `cua-driver` MCP 服务。",
                cnx_protocol::cua_env::cua_driver_install_command_for_current_os()
            ))
        } else {
            item.remediation.clone()
        };
        if let Some(rem_text) = rem {
            if is_zh {
                out.push_str(&format!("  - 修复引导: {rem_text}\n"));
            } else {
                out.push_str(&format!("  - Remediation: {rem_text}\n"));
            }
        }
    }
    if is_zh {
        out.push_str(&format!(
            "\n托管缓存：{} 个文件（{:.2} MB）。可前往「设置 -> 扩展与能力 -> 环境健康体检」一键清理过期缓存。",
            report.cache_files,
            report.cache_bytes as f64 / (1024.0 * 1024.0)
        ));
    } else {
        out.push_str(&format!(
            "\nManaged caches: {} files ({:.2} MB). Use Settings -> Security & Environment or `cnx-cli doctor --clean` to prune old caches.",
            report.cache_files,
            report.cache_bytes as f64 / (1024.0 * 1024.0)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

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

    #[test]
    fn remote_and_voice_checks_flag_loopback_only_or_expired_relay_and_pass_when_reachable() {
        let warn_checks = build_remote_and_voice_checks(Some(&RemoteDoctorInput {
            remote_config: Some(crate::remote_control::RemoteControlConfig {
                enabled: true,
                bind_port: 8788,
                allow_lan_or_tailscale: false,
                advertise_host: String::new(),
                relay_enabled: false,
                ..Default::default()
            }),
            gateway_listening_addr: Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8788)),
            paired_device_count: Some(1),
            keep_awake_active: Some(true),
            ..Default::default()
        }));
        let rc_warn = warn_checks
            .iter()
            .find(|c| c.id == "remote_control")
            .expect("remote_control check");
        assert_eq!(rc_warn.status, DoctorCheckStatus::Warn);

        let relay_warn = build_remote_and_voice_checks(Some(&RemoteDoctorInput {
            remote_config: Some(crate::remote_control::RemoteControlConfig {
                enabled: true,
                bind_port: 8788,
                allow_lan_or_tailscale: true,
                relay_enabled: true,
                relay_endpoint: "ws://localhost:8790".into(),
                ..Default::default()
            }),
            gateway_listening_addr: Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8788)),
            relay_snapshot: Some(crate::remote_control::RelayClientSnapshot {
                state: crate::remote_control::RelayConnectionState::QuotaExceeded,
                last_error: Some("Quota Exceeded (4002)".into()),
                ..Default::default()
            }),
            ..Default::default()
        }));
        let rc_relay = relay_warn
            .iter()
            .find(|c| c.id == "remote_control")
            .unwrap();
        assert_eq!(rc_relay.status, DoctorCheckStatus::Warn);
        assert!(rc_relay
            .remediation
            .as_deref()
            .unwrap_or("")
            .contains("4002"));

        let ok_checks = build_remote_and_voice_checks(Some(&RemoteDoctorInput {
            remote_config: Some(crate::remote_control::RemoteControlConfig {
                enabled: true,
                bind_port: 8788,
                allow_lan_or_tailscale: true,
                advertise_host: "macbook-pro.local".into(),
                ..Default::default()
            }),
            gateway_listening_addr: Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8788)),
            paired_device_count: Some(2),
            keep_awake_active: Some(true),
            ..Default::default()
        }));
        let rc_ok = ok_checks
            .iter()
            .find(|c| c.id == "remote_control")
            .expect("remote_control check");
        assert_eq!(rc_ok.status, DoctorCheckStatus::Ok);
        assert!(rc_ok.detail.contains("macbook-pro.local:8788"));
    }

    #[test]
    fn missing_git_doctor_markdown_includes_localized_install_guidance() {
        let report = DoctorReport {
            items: vec![DoctorCheckItem {
                id: "git".into(),
                label: "Git CLI".into(),
                status: DoctorCheckStatus::Error,
                detail: format!(
                    "not installed (install via `{}`)",
                    cnx_protocol::git_env::git_install_command_for_current_os()
                ),
                remediation: Some(cnx_protocol::git_env::git_remediation_en()),
            }],
            cache_bytes: 0,
            cache_files: 0,
            ok_count: 0,
            warn_count: 0,
            error_count: 1,
        };
        let zh = format_doctor_markdown_localized(&report, true);
        assert!(zh.contains("未安装"));
        assert!(zh.contains("修复引导:"));
        assert!(zh.contains(cnx_protocol::git_env::git_install_command_for_current_os()));
    }

    #[test]
    fn cua_driver_permissions_and_antigravity_mcp_doctor_checks_cover_ok_and_warn_states() {
        use cnx_protocol::cua_env::HostCuaDriverStatus;
        use cnx_tools::tools::desktop::{
            DesktopPermissionsReport, PermissionItem, PermissionState,
        };

        let gemini_ok = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(gemini_ok.path().join("config")).unwrap();
        std::fs::create_dir_all(gemini_ok.path().join("antigravity-cli")).unwrap();
        std::fs::write(
            gemini_ok.path().join("config/mcp_config.json"),
            r#"{
                "mcpServers": {
                    "cua-driver": {
                        "command": "/Users/demo/.local/bin/cua-driver",
                        "args": ["mcp"]
                    }
                }
            }"#,
        )
        .unwrap();
        std::fs::write(
            gemini_ok.path().join("antigravity-cli/settings.json"),
            r#"{
                "permissions": {
                    "allow": ["mcp(cua-driver/*)"]
                }
            }"#,
        )
        .unwrap();

        let perms_ok = DesktopPermissionsReport {
            platform: "macOS".into(),
            abort_hotkey: "⌘⇧Esc".into(),
            items: vec![
                PermissionItem {
                    id: "accessibility".into(),
                    name_zh: "辅助功能".into(),
                    name_en: "Accessibility".into(),
                    state: PermissionState::Granted,
                    detail_zh: String::new(),
                    detail_en: String::new(),
                    can_request: false,
                    can_open_settings: true,
                },
                PermissionItem {
                    id: "screen_recording".into(),
                    name_zh: "屏幕录制".into(),
                    name_en: "Screen Recording".into(),
                    state: PermissionState::Granted,
                    detail_zh: String::new(),
                    detail_en: String::new(),
                    can_request: false,
                    can_open_settings: true,
                },
            ],
        };
        let cua_installed = HostCuaDriverStatus::Installed {
            binary_path: PathBuf::from("/Users/demo/.local/bin/cua-driver"),
            version: "cua-driver 0.4.2".into(),
        };

        let checks_ok = build_cua_and_computer_use_checks_with(
            &cua_installed,
            &perms_ok,
            Some(gemini_ok.path()),
        );
        assert_eq!(checks_ok.len(), 3);
        assert_eq!(checks_ok[0].id, "cua_driver");
        assert_eq!(checks_ok[0].status, DoctorCheckStatus::Ok);
        assert!(checks_ok[0].detail.contains("cua-driver 0.4.2"));
        assert_eq!(checks_ok[1].id, "desktop_permissions");
        assert_eq!(checks_ok[1].status, DoctorCheckStatus::Ok);
        assert!(checks_ok[1]
            .detail
            .contains("Accessibility=granted, Screen Recording=granted"));
        assert_eq!(checks_ok[2].id, "antigravity_mcp");
        assert_eq!(checks_ok[2].status, DoctorCheckStatus::Ok);
        assert!(checks_ok[2]
            .detail
            .contains("cua-driver synced (approval=auto, run_script=prompt)"));

        // Warn branch: missing cua-driver, denied Screen Recording, and invalid .strict() field in ~/.gemini
        let gemini_bad = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(gemini_bad.path().join("config")).unwrap();
        std::fs::write(
            gemini_bad.path().join("config/mcp_config.json"),
            r#"{
                "mcpServers": {
                    "cua-driver": {
                        "commnd": "cua-driver"
                    }
                }
            }"#,
        )
        .unwrap();
        let mut perms_denied = perms_ok;
        perms_denied.items[1].state = PermissionState::Denied;
        let checks_warn = build_cua_and_computer_use_checks_with(
            &HostCuaDriverStatus::NotInstalled,
            &perms_denied,
            Some(gemini_bad.path()),
        );
        assert_eq!(checks_warn[0].status, DoctorCheckStatus::Warn);
        assert_eq!(checks_warn[1].status, DoctorCheckStatus::Warn);
        assert!(checks_warn[1].detail.contains("Screen Recording=DENIED"));
        assert!(checks_warn[1]
            .remediation
            .as_deref()
            .unwrap_or("")
            .contains("Screen Recording"));
        assert_eq!(checks_warn[2].status, DoctorCheckStatus::Warn);
        assert!(checks_warn[2].detail.contains("isolated by .strict()"));

        let zh_report = DoctorReport {
            items: checks_warn,
            cache_bytes: 0,
            cache_files: 0,
            ok_count: 0,
            warn_count: 3,
            error_count: 0,
        };
        let zh_md = format_doctor_markdown_localized(&zh_report, true);
        assert!(zh_md.contains("Cua Driver 后台操控驱动 (cua-driver)"));
        assert!(zh_md.contains("Computer Use 系统权限 (辅助功能 / 屏幕录制)"));
        assert!(zh_md.contains("Antigravity MCP 同步状态 (~/.gemini)"));
    }
}
