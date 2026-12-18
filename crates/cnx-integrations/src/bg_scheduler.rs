//! OS-level unattended background scheduler for local Automations.
//!
//! Enables scheduled automations to continue running on time even when the desktop GUI window
//! is closed by registering a lightweight user-session timer (`launchd` LaunchAgent on macOS,
//! `systemd --user` timer on Linux, and Windows Task Scheduler user job on Windows) invoking
//! `<executable> --run-due-automations`.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MACOS_LAUNCH_AGENT_LABEL: &str = "com.codexnative.automations";
pub const LINUX_SYSTEMD_UNIT_NAME: &str = "codex-native-automations";
pub const WINDOWS_SCHTASK_NAME: &str = "CodexNativeAutomations";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetSchedulerOs {
    MacOs,
    Linux,
    Windows,
}

impl TargetSchedulerOs {
    pub const fn current() -> Option<Self> {
        if cfg!(target_os = "macos") {
            Some(Self::MacOs)
        } else if cfg!(target_os = "linux") {
            Some(Self::Linux)
        } else if cfg!(target_os = "windows") {
            Some(Self::Windows)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OsSchedulerStatus {
    pub supported: bool,
    pub installed: bool,
    pub platform_mechanism: &'static str,
    pub descriptor_path: Option<PathBuf>,
}

fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn systemd_quote(raw: &str) -> String {
    format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn render_macos_launchd_plist(exe_path: &Path, log_dir: &Path) -> String {
    let exe = xml_escape(&exe_path.to_string_lossy());
    let out_log = xml_escape(&log_dir.join("bg-automations.log").to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{MACOS_LAUNCH_AGENT_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>--run-due-automations</string>
  </array>
  <key>StartInterval</key>
  <integer>60</integer>
  <key>RunAtLoad</key>
  <false/>
  <key>ProcessType</key>
  <string>Background</string>
  <key>StandardOutPath</key>
  <string>{out_log}</string>
  <key>StandardErrorPath</key>
  <string>{out_log}</string>
</dict>
</plist>
"#
    )
}

pub fn render_linux_systemd_service_and_timer(exe_path: &Path) -> (String, String) {
    let quoted_exe = systemd_quote(&exe_path.to_string_lossy());
    let service = format!(
        "[Unit]\n\
         Description=Codex Native Unattended Automation Runner\n\n\
         [Service]\n\
         Type=oneshot\n\
         ExecStart={quoted_exe} --run-due-automations\n"
    );
    let timer = format!(
        "[Unit]\n\
         Description=Run due Codex Native automations every minute\n\n\
         [Timer]\n\
         OnBootSec=60s\n\
         OnUnitActiveSec=60s\n\
         Persistent=true\n\
         Unit={LINUX_SYSTEMD_UNIT_NAME}.service\n\n\
         [Install]\n\
         WantedBy=timers.target\n"
    );
    (service, timer)
}

pub fn build_windows_schtasks_create_args(exe_path: &Path) -> Vec<String> {
    let tr = format!("\"{}\" --run-due-automations", exe_path.to_string_lossy());
    vec![
        "/Create".into(),
        "/SC".into(),
        "MINUTE".into(),
        "/MO".into(),
        "1".into(),
        "/TN".into(),
        WINDOWS_SCHTASK_NAME.into(),
        "/TR".into(),
        tr,
        "/F".into(),
    ]
}

fn user_home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

pub fn macos_plist_path_in(home: &Path) -> PathBuf {
    home.join("Library")
        .join("LaunchAgents")
        .join(format!("{MACOS_LAUNCH_AGENT_LABEL}.plist"))
}

pub fn linux_systemd_paths_in(home: &Path) -> (PathBuf, PathBuf) {
    let dir = home.join(".config").join("systemd").join("user");
    (
        dir.join(format!("{LINUX_SYSTEMD_UNIT_NAME}.service")),
        dir.join(format!("{LINUX_SYSTEMD_UNIT_NAME}.timer")),
    )
}

pub fn windows_schtask_manifest_path_in(home: &Path) -> PathBuf {
    home.join(".codex-native")
        .join("scheduler")
        .join(format!("{WINDOWS_SCHTASK_NAME}.args.json"))
}

pub fn inspect_os_background_scheduler_status_in(
    home: &Path,
    os: TargetSchedulerOs,
) -> OsSchedulerStatus {
    match os {
        TargetSchedulerOs::MacOs => {
            let plist = macos_plist_path_in(home);
            OsSchedulerStatus {
                supported: true,
                installed: plist.is_file(),
                platform_mechanism: "macOS LaunchAgent (launchd)",
                descriptor_path: Some(plist),
            }
        }
        TargetSchedulerOs::Linux => {
            let (svc, timer) = linux_systemd_paths_in(home);
            OsSchedulerStatus {
                supported: true,
                installed: svc.is_file() && timer.is_file(),
                platform_mechanism: "Linux systemd --user timer",
                descriptor_path: Some(timer),
            }
        }
        TargetSchedulerOs::Windows => {
            let manifest = windows_schtask_manifest_path_in(home);
            OsSchedulerStatus {
                supported: true,
                installed: manifest.is_file(),
                platform_mechanism: "Windows Task Scheduler",
                descriptor_path: Some(manifest),
            }
        }
    }
}

pub fn write_os_background_scheduler_descriptors_in(
    home: &Path,
    exe: &Path,
    os: TargetSchedulerOs,
) -> Result<OsSchedulerStatus> {
    let log_dir = home.join(".codex-native").join("logs");
    std::fs::create_dir_all(&log_dir)?;
    match os {
        TargetSchedulerOs::MacOs => {
            let plist_path = macos_plist_path_in(home);
            if let Some(parent) = plist_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&plist_path, render_macos_launchd_plist(exe, &log_dir))?;
        }
        TargetSchedulerOs::Linux => {
            let (svc_path, timer_path) = linux_systemd_paths_in(home);
            if let Some(parent) = svc_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let (svc, tmr) = render_linux_systemd_service_and_timer(exe);
            std::fs::write(&svc_path, svc)?;
            std::fs::write(&timer_path, tmr)?;
        }
        TargetSchedulerOs::Windows => {
            let manifest_path = windows_schtask_manifest_path_in(home);
            if let Some(parent) = manifest_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let args = build_windows_schtasks_create_args(exe);
            std::fs::write(&manifest_path, serde_json::to_vec_pretty(&args)?)?;
        }
    }
    Ok(inspect_os_background_scheduler_status_in(home, os))
}

pub fn remove_os_background_scheduler_descriptors_in(
    home: &Path,
    os: TargetSchedulerOs,
) -> Result<OsSchedulerStatus> {
    match os {
        TargetSchedulerOs::MacOs => {
            let plist_path = macos_plist_path_in(home);
            if plist_path.exists() {
                let _ = std::fs::remove_file(&plist_path);
            }
        }
        TargetSchedulerOs::Linux => {
            let (svc_path, timer_path) = linux_systemd_paths_in(home);
            if timer_path.exists() {
                let _ = std::fs::remove_file(&timer_path);
            }
            if svc_path.exists() {
                let _ = std::fs::remove_file(&svc_path);
            }
        }
        TargetSchedulerOs::Windows => {
            let manifest_path = windows_schtask_manifest_path_in(home);
            if manifest_path.exists() {
                let _ = std::fs::remove_file(&manifest_path);
            }
        }
    }
    Ok(inspect_os_background_scheduler_status_in(home, os))
}

pub fn inspect_os_background_scheduler_status() -> OsSchedulerStatus {
    let home = user_home_dir();
    match TargetSchedulerOs::current() {
        Some(TargetSchedulerOs::Windows) => {
            let mut cmd = Command::new("schtasks");
            cnx_protocol::process::hide_std_console_window(&mut cmd);
            let installed = cmd
                .args(["/Query", "/TN", WINDOWS_SCHTASK_NAME])
                .output()
                .is_ok_and(|o| o.status.success());
            OsSchedulerStatus {
                supported: true,
                installed,
                platform_mechanism: "Windows Task Scheduler",
                descriptor_path: Some(windows_schtask_manifest_path_in(&home)),
            }
        }
        Some(os) => inspect_os_background_scheduler_status_in(&home, os),
        None => OsSchedulerStatus {
            supported: false,
            installed: false,
            platform_mechanism: "Unsupported OS",
            descriptor_path: None,
        },
    }
}

pub fn resolve_automation_runner_executable_from(current_exe: &Path) -> PathBuf {
    if let Some(dir) = current_exe.parent() {
        for cli_name in ["cnx-cli", "cnx-cli.exe"] {
            let sibling_cli = dir.join(cli_name);
            if sibling_cli.is_file() {
                return sibling_cli;
            }
        }
    }
    current_exe.to_path_buf()
}

pub fn resolve_automation_runner_executable() -> Result<PathBuf> {
    let cur = std::env::current_exe().context("Unable to resolve current executable path")?;
    Ok(resolve_automation_runner_executable_from(&cur))
}

pub fn install_os_background_scheduler(exe_override: Option<&Path>) -> Result<OsSchedulerStatus> {
    let exe = match exe_override {
        Some(p) => p.to_path_buf(),
        None => resolve_automation_runner_executable()?,
    };
    let home = user_home_dir();

    match TargetSchedulerOs::current() {
        Some(TargetSchedulerOs::MacOs) => {
            write_os_background_scheduler_descriptors_in(&home, &exe, TargetSchedulerOs::MacOs)?;
            let plist_path = macos_plist_path_in(&home);
            let _ = Command::new("launchctl")
                .args(["unload", "-w"])
                .arg(&plist_path)
                .output();
            let _ = Command::new("launchctl")
                .args(["load", "-w"])
                .arg(&plist_path)
                .output();
        }
        Some(TargetSchedulerOs::Linux) => {
            write_os_background_scheduler_descriptors_in(&home, &exe, TargetSchedulerOs::Linux)?;
            let _ = Command::new("systemctl")
                .args(["--user", "daemon-reload"])
                .output();
            let _ = Command::new("systemctl")
                .args([
                    "--user",
                    "enable",
                    "--now",
                    &format!("{LINUX_SYSTEMD_UNIT_NAME}.timer"),
                ])
                .output();
        }
        Some(TargetSchedulerOs::Windows) => {
            let args = build_windows_schtasks_create_args(&exe);
            let mut cmd = Command::new("schtasks");
            cnx_protocol::process::hide_std_console_window(&mut cmd);
            let out = cmd
                .args(&args)
                .output()
                .context("Failed executing schtasks /Create")?;
            anyhow::ensure!(
                out.status.success(),
                "schtasks /Create failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
            write_os_background_scheduler_descriptors_in(&home, &exe, TargetSchedulerOs::Windows)?;
        }
        None => {}
    }
    Ok(inspect_os_background_scheduler_status())
}

pub fn uninstall_os_background_scheduler() -> Result<OsSchedulerStatus> {
    let home = user_home_dir();
    match TargetSchedulerOs::current() {
        Some(TargetSchedulerOs::MacOs) => {
            let plist_path = macos_plist_path_in(&home);
            if plist_path.exists() {
                let _ = Command::new("launchctl")
                    .args(["unload", "-w"])
                    .arg(&plist_path)
                    .output();
            }
            remove_os_background_scheduler_descriptors_in(&home, TargetSchedulerOs::MacOs)?;
        }
        Some(TargetSchedulerOs::Linux) => {
            let _ = Command::new("systemctl")
                .args([
                    "--user",
                    "disable",
                    "--now",
                    &format!("{LINUX_SYSTEMD_UNIT_NAME}.timer"),
                ])
                .output();
            remove_os_background_scheduler_descriptors_in(&home, TargetSchedulerOs::Linux)?;
        }
        Some(TargetSchedulerOs::Windows) => {
            let mut cmd = Command::new("schtasks");
            cnx_protocol::process::hide_std_console_window(&mut cmd);
            let _ = cmd
                .args(["/Delete", "/TN", WINDOWS_SCHTASK_NAME, "/F"])
                .output();
            remove_os_background_scheduler_descriptors_in(&home, TargetSchedulerOs::Windows)?;
        }
        None => {}
    }
    Ok(inspect_os_background_scheduler_status())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_launchd_systemd_and_windows_scheduler_descriptors() {
        let exe = Path::new("/Applications/Codex Native.app/Contents/MacOS/cnx-cli");
        let log_dir = Path::new("/Users/dev/.codex-native/logs");
        let plist = render_macos_launchd_plist(exe, log_dir);
        assert!(plist.contains(MACOS_LAUNCH_AGENT_LABEL));
        assert!(plist.contains("<string>--run-due-automations</string>"));
        assert!(plist.contains("<integer>60</integer>"));

        let (svc, timer) =
            render_linux_systemd_service_and_timer(Path::new("/opt/codex native/cnx-cli"));
        assert!(svc.contains("ExecStart=\"/opt/codex native/cnx-cli\" --run-due-automations"));
        assert!(timer.contains("OnUnitActiveSec=60s"));
        assert!(timer.contains("Persistent=true"));

        let win_args = build_windows_schtasks_create_args(Path::new(
            r"C:\Program Files\Codex Native\cnx-cli.exe",
        ));
        assert!(win_args.contains(&WINDOWS_SCHTASK_NAME.to_string()));
        assert!(win_args
            .iter()
            .any(|a| a.contains("cnx-cli.exe\" --run-due-automations")));
    }
}
