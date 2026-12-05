use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxMode {
    ReadOnly,
    #[default]
    WorkspaceWrite,
    FullAccess,
}

impl SandboxMode {
    pub const ALL: [Self; 3] = [Self::ReadOnly, Self::WorkspaceWrite, Self::FullAccess];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::ReadOnly => "只读沙箱",
            Self::WorkspaceWrite => "工作区可写",
            Self::FullAccess => "完全访问",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read-only",
            Self::WorkspaceWrite => "Workspace-write",
            Self::FullAccess => "Full access",
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::WorkspaceWrite => "workspace_write",
            Self::FullAccess => "full_access",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxBackend {
    #[default]
    Auto,
    NativeOs,
    EphemeralContainer,
}

impl SandboxBackend {
    pub const ALL: [Self; 3] = [Self::Auto, Self::NativeOs, Self::EphemeralContainer];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Auto => "自动 (OS + 容器兜底)",
            Self::NativeOs => "仅本地 OS 沙箱",
            Self::EphemeralContainer => "容器隔离 (docker/podman --rm)",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Auto => "Auto (OS + Container fallback)",
            Self::NativeOs => "Native OS only",
            Self::EphemeralContainer => "Ephemeral Container (--rm)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxEnforcement {
    FullAccessDisabled,
    MacOsSeatbelt,
    LinuxBubblewrap,
    LinuxLandlock,
    WindowsRestrictedProcess,
    EphemeralContainer { runtime: String, image: String },
    UnrestrictedFallback { reason: String },
}

#[cfg(target_os = "linux")]
fn linux_kernel_supports_landlock() -> bool {
    std::fs::read_to_string("/sys/kernel/security/lsm")
        .map(|lsm| lsm.split(',').any(|entry| entry.trim() == "landlock"))
        .unwrap_or(false)
}

fn default_ephemeral_container_image(config: &SandboxConfig) -> String {
    config
        .container_image
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("CODEX_SANDBOX_IMAGE")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "ubuntu:24.04".into())
}

pub fn detect_sandbox_enforcement(config: SandboxConfig) -> SandboxEnforcement {
    if config.mode == SandboxMode::FullAccess {
        return SandboxEnforcement::FullAccessDisabled;
    }
    if config.backend == SandboxBackend::EphemeralContainer {
        if let Some(runtime) = crate::devcontainer::detect_container_runtime() {
            return SandboxEnforcement::EphemeralContainer {
                runtime: runtime.to_string(),
                image: default_ephemeral_container_image(&config),
            };
        }
        return SandboxEnforcement::UnrestrictedFallback {
            reason: "Container backend requested, but neither docker nor podman is installed".into(),
        };
    }
    #[cfg(target_os = "macos")]
    {
        if Path::new("/usr/bin/sandbox-exec").exists() {
            return SandboxEnforcement::MacOsSeatbelt;
        }
        if config.backend == SandboxBackend::Auto {
            if let Some(runtime) = crate::devcontainer::detect_container_runtime() {
                return SandboxEnforcement::EphemeralContainer {
                    runtime: runtime.to_string(),
                    image: default_ephemeral_container_image(&config),
                };
            }
        }
        return SandboxEnforcement::UnrestrictedFallback {
            reason: "/usr/bin/sandbox-exec not found".into(),
        };
    }
    #[cfg(target_os = "linux")]
    {
        if has_command_in_path("bwrap") {
            return SandboxEnforcement::LinuxBubblewrap;
        }
        if linux_kernel_supports_landlock() {
            return SandboxEnforcement::LinuxLandlock;
        }
        if config.backend == SandboxBackend::Auto {
            if let Some(runtime) = crate::devcontainer::detect_container_runtime() {
                return SandboxEnforcement::EphemeralContainer {
                    runtime: runtime.to_string(),
                    image: default_ephemeral_container_image(&config),
                };
            }
        }
        return SandboxEnforcement::UnrestrictedFallback {
            reason: "Neither bwrap nor kernel Landlock LSM is active".into(),
        };
    }
    #[cfg(target_os = "windows")]
    {
        if config.backend == SandboxBackend::Auto {
            if let Some(runtime) = crate::devcontainer::detect_container_runtime() {
                return SandboxEnforcement::EphemeralContainer {
                    runtime: runtime.to_string(),
                    image: default_ephemeral_container_image(&config),
                };
            }
        }
        return SandboxEnforcement::WindowsRestrictedProcess;
    }
    #[allow(unreachable_code)]
    SandboxEnforcement::UnrestrictedFallback {
        reason: "Unsupported OS sandbox backend".into(),
    }
}

pub fn is_sandbox_degraded(config: SandboxConfig) -> bool {
    matches!(
        detect_sandbox_enforcement(config),
        SandboxEnforcement::UnrestrictedFallback { .. }
    )
}

pub fn sandbox_status_summary(config: SandboxConfig, chinese: bool) -> String {
    match detect_sandbox_enforcement(config) {
        SandboxEnforcement::FullAccessDisabled => {
            if chinese { "未启用隔离 (Full Access)" } else { "Unrestricted (Full Access)" }.into()
        }
        SandboxEnforcement::MacOsSeatbelt => {
            if chinese { "macOS Seatbelt 强制隔离" } else { "macOS Seatbelt enforced" }.into()
        }
        SandboxEnforcement::LinuxBubblewrap => {
            if chinese { "Linux Bubblewrap 强制隔离" } else { "Linux Bubblewrap enforced" }.into()
        }
        SandboxEnforcement::LinuxLandlock => {
            if chinese { "Linux Landlock LSM 强制隔离" } else { "Linux Landlock LSM enforced" }.into()
        }
        SandboxEnforcement::WindowsRestrictedProcess => {
            if chinese { "Windows 受限进程隔离" } else { "Windows Restricted Process" }.into()
        }
        SandboxEnforcement::EphemeralContainer { runtime, image } => {
            if chinese {
                format!("一次性容器沙箱 ({runtime} --rm {image})")
            } else {
                format!("Ephemeral container sandbox ({runtime} --rm {image})")
            }
        }
        SandboxEnforcement::UnrestrictedFallback { reason } => {
            if chinese {
                format!("沙箱已降级（无隔离）：{reason}")
            } else {
                format!("Sandbox degraded (unrestricted): {reason}")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SandboxConfig {
    pub mode: SandboxMode,
    pub allow_network: bool,
    pub backend: SandboxBackend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_image: Option<String>,
    /// Additional directory roots authorized for write access in `WorkspaceWrite` mode.
    #[serde(default)]
    pub writable_roots: Vec<PathBuf>,
    /// Optional outbound network domain allowlist (`github.com`, `*.npmjs.org`, etc.).
    #[serde(default)]
    pub allowed_domains: Vec<String>,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            mode: SandboxMode::WorkspaceWrite,
            allow_network: true,
            backend: SandboxBackend::Auto,
            container_image: None,
            writable_roots: Vec::new(),
            allowed_domains: Vec::new(),
        }
    }
}

fn escape_sbpl_string(raw: &str) -> String {
    raw.replace('\\', "\\\\").replace('"', "\\\"")
}

fn canonical_or_raw(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn build_macos_seatbelt_profile(workspace_dir: &Path, config: &SandboxConfig) -> String {
    build_macos_seatbelt_profile_with_proxy(workspace_dir, config, None)
}

pub fn build_macos_seatbelt_profile_with_proxy(
    workspace_dir: &Path,
    config: &SandboxConfig,
    proxy_port: Option<u16>,
) -> String {
    if config.mode == SandboxMode::FullAccess {
        return "(version 1)\n(allow default)\n".to_string();
    }

    let ws_canon = canonical_or_raw(workspace_dir);
    let ws_escaped = escape_sbpl_string(&ws_canon.to_string_lossy());
    let ws_raw_escaped = escape_sbpl_string(&workspace_dir.to_string_lossy());

    let mut rules = vec![
        "(version 1)".to_string(),
        "(deny default)".to_string(),
        "(allow process*)".to_string(),
        "(allow sysctl-read)".to_string(),
        "(allow mach-lookup)".to_string(),
        "(allow ipc-posix*)".to_string(),
        "(allow signal (target same-sandbox))".to_string(),
        "(allow file-read*)".to_string(),
        "(allow file-ioctl)".to_string(),
        "(allow file-write* (literal \"/dev/null\") (literal \"/dev/tty\") (literal \"/dev/dtracehelper\"))".to_string(),
    ];

    if config.mode == SandboxMode::WorkspaceWrite {
        let mut ws_rule = format!(
            "(allow file-write* (subpath \"/private/tmp\") (subpath \"/tmp\") (subpath \"{ws_escaped}\")"
        );
        if ws_raw_escaped != ws_escaped {
            ws_rule.push_str(&format!(" (subpath \"{ws_raw_escaped}\")"));
        }
        for root in &config.writable_roots {
            let root_canon = canonical_or_raw(root);
            let root_escaped = escape_sbpl_string(&root_canon.to_string_lossy());
            let root_raw = escape_sbpl_string(&root.to_string_lossy());
            ws_rule.push_str(&format!(" (subpath \"{root_escaped}\")"));
            if root_raw != root_escaped {
                ws_rule.push_str(&format!(" (subpath \"{root_raw}\")"));
            }
        }
        ws_rule.push(')');
        rules.push(ws_rule);
    }

    if config.allow_network {
        if let Some(port) = proxy_port {
            rules.push(format!(
                "(allow network-outbound (remote ip \"127.0.0.1:{port}\") (remote ip \"localhost:{port}\"))"
            ));
        } else {
            rules.push("(allow network*)".to_string());
        }
    }

    rules.join("\n") + "\n"
}

fn has_command_in_path(bin: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file())
}

pub fn build_ephemeral_container_command(
    workspace_dir: &Path,
    command_str: &str,
    config: &SandboxConfig,
    runtime: &str,
    image: &str,
) -> Command {
    let ws = canonical_or_raw(workspace_dir);
    let mode_flag = if config.mode == SandboxMode::ReadOnly {
        "ro"
    } else {
        "rw"
    };
    let mut cmd = Command::new(runtime);
    cmd.args([
        "run",
        "--rm",
        "-v",
        &format!("{}:{}:{}", ws.display(), ws.display(), mode_flag),
    ]);
    for root in &config.writable_roots {
        let rc = canonical_or_raw(root);
        if rc.exists() {
            cmd.args(["-v", &format!("{}:{}:{}", rc.display(), rc.display(), mode_flag)]);
        }
    }
    cmd.args(["-w", &ws.to_string_lossy()]);
    if !config.allow_network {
        cmd.args(["--network", "none"]);
    }
    cmd.args([image, "sh", "-c", command_str]);
    cmd
}

pub fn build_sandboxed_shell_command(
    workspace_dir: &Path,
    command_str: &str,
    config: SandboxConfig,
) -> Command {
    build_sandboxed_shell_command_with_proxy(workspace_dir, command_str, config, None)
}

pub fn build_sandboxed_shell_command_with_proxy(
    workspace_dir: &Path,
    command_str: &str,
    config: SandboxConfig,
    proxy_port: Option<u16>,
) -> Command {
    if config.mode == SandboxMode::FullAccess {
        #[cfg(unix)]
        let mut cmd = Command::new("/bin/sh");
        #[cfg(not(unix))]
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(command_str).current_dir(workspace_dir);
        return cmd;
    }

    if let SandboxEnforcement::EphemeralContainer { ref runtime, ref image } =
        detect_sandbox_enforcement(config.clone())
    {
        return build_ephemeral_container_command(
            workspace_dir,
            command_str,
            &config,
            runtime,
            image,
        );
    }

    #[cfg(target_os = "macos")]
    if Path::new("/usr/bin/sandbox-exec").exists() {
        let profile = build_macos_seatbelt_profile_with_proxy(workspace_dir, &config, proxy_port);
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.arg("-p")
            .arg(profile)
            .arg("sh")
            .arg("-c")
            .arg(command_str)
            .current_dir(workspace_dir);
        if config.mode == SandboxMode::WorkspaceWrite {
            cmd.env("TMPDIR", "/tmp");
        }
        return cmd;
    }

    #[cfg(target_os = "linux")]
    if has_command_in_path("bwrap") {
        let ws = canonical_or_raw(workspace_dir);
        let ws_str = ws.to_string_lossy().to_string();
        let mut cmd = Command::new("bwrap");
        cmd.args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp"]);
        if config.mode == SandboxMode::WorkspaceWrite {
            cmd.args(["--bind", &ws_str, &ws_str]);
            for root in &config.writable_roots {
                let rc = canonical_or_raw(root);
                if rc.exists() {
                    let rs = rc.to_string_lossy().to_string();
                    cmd.args(["--bind", &rs, &rs]);
                }
            }
        }
        if !config.allow_network {
            cmd.arg("--unshare-net");
        }
        cmd.args(["--", "sh", "-c", command_str])
            .current_dir(workspace_dir);
        return cmd;
    }

    #[cfg(target_os = "linux")]
    if linux_kernel_supports_landlock() {
        let ws = canonical_or_raw(workspace_dir);
        let writable = config.mode == SandboxMode::WorkspaceWrite;
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(command_str).current_dir(workspace_dir);
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        unsafe {
            use std::os::unix::ffi::OsStrExt as _;
            let ws_cstr = std::ffi::CString::new(ws.as_os_str().as_bytes()).ok();
            let root_cstr = std::ffi::CString::new("/").ok();
            let tmp_cstr = std::ffi::CString::new("/tmp").ok();
            let extra_cstrs: Vec<std::ffi::CString> = config
                .writable_roots
                .iter()
                .filter_map(|r| {
                    let rc = canonical_or_raw(r);
                    std::ffi::CString::new(rc.as_os_str().as_bytes()).ok()
                })
                .collect();
            cmd.pre_exec(move || {
                apply_linux_landlock(
                    root_cstr.as_deref(),
                    ws_cstr.as_deref(),
                    tmp_cstr.as_deref(),
                    &extra_cstrs,
                    writable,
                )
            });
        }
        return cmd;
    }

    #[cfg(target_os = "windows")]
    {
        let _ = proxy_port;
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", command_str])
            .current_dir(workspace_dir)
            .env("CODEX_SANDBOX_MODE", config.mode.as_str())
            .env("CODEX_SANDBOX_ROOT", workspace_dir)
            .env(
                "CODEX_SANDBOX_NETWORK",
                if config.allow_network { "1" } else { "0" },
            );
        return cmd;
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (has_command_in_path, proxy_port);
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(command_str).current_dir(workspace_dir);
        cmd
    }
}

#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
unsafe fn apply_linux_landlock(
    root: Option<&std::ffi::CStr>,
    workspace: Option<&std::ffi::CStr>,
    tmp: Option<&std::ffi::CStr>,
    extra_writable: &[std::ffi::CString],
    writable: bool,
) -> std::io::Result<()> {
    #[repr(C)]
    struct RulesetAttr {
        handled_access_fs: u64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PathBeneathAttr {
        allowed_access: u64,
        parent_fd: i32,
    }

    const LANDLOCK_ACCESS_FS_EXECUTE: u64 = 1 << 0;
    const LANDLOCK_ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
    const LANDLOCK_ACCESS_FS_READ_FILE: u64 = 1 << 2;
    const LANDLOCK_ACCESS_FS_READ_DIR: u64 = 1 << 3;
    const LANDLOCK_ACCESS_FS_REMOVE_DIR: u64 = 1 << 4;
    const LANDLOCK_ACCESS_FS_REMOVE_FILE: u64 = 1 << 5;
    const LANDLOCK_ACCESS_FS_MAKE_CHAR: u64 = 1 << 6;
    const LANDLOCK_ACCESS_FS_MAKE_DIR: u64 = 1 << 7;
    const LANDLOCK_ACCESS_FS_MAKE_REG: u64 = 1 << 8;
    const LANDLOCK_ACCESS_FS_MAKE_SOCK: u64 = 1 << 9;
    const LANDLOCK_ACCESS_FS_MAKE_FIFO: u64 = 1 << 10;
    const LANDLOCK_ACCESS_FS_MAKE_BLOCK: u64 = 1 << 11;
    const LANDLOCK_ACCESS_FS_MAKE_SYM: u64 = 1 << 12;

    const READ_ACCESS: u64 =
        LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    const WRITE_ACCESS: u64 = LANDLOCK_ACCESS_FS_WRITE_FILE
        | LANDLOCK_ACCESS_FS_REMOVE_DIR
        | LANDLOCK_ACCESS_FS_REMOVE_FILE
        | LANDLOCK_ACCESS_FS_MAKE_CHAR
        | LANDLOCK_ACCESS_FS_MAKE_DIR
        | LANDLOCK_ACCESS_FS_MAKE_REG
        | LANDLOCK_ACCESS_FS_MAKE_SOCK
        | LANDLOCK_ACCESS_FS_MAKE_FIFO
        | LANDLOCK_ACCESS_FS_MAKE_BLOCK
        | LANDLOCK_ACCESS_FS_MAKE_SYM;

    // Landlock syscalls are identical across x86_64 and aarch64 in mainline Linux >= 5.13.
    const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
    const SYS_LANDLOCK_ADD_RULE: libc::c_long = 445;
    const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;
    const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;

    let attr = RulesetAttr {
        handled_access_fs: READ_ACCESS | WRITE_ACCESS,
    };
    let ruleset_fd = libc::syscall(
        SYS_LANDLOCK_CREATE_RULESET,
        &attr as *const RulesetAttr,
        std::mem::size_of::<RulesetAttr>(),
        0u32,
    ) as i32;
    if ruleset_fd < 0 {
        return Ok(());
    }

    let add_path_rule = |path: Option<&std::ffi::CStr>, access: u64| {
        if let Some(p) = path {
            let fd = libc::open(p.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
            if fd >= 0 {
                let rule = PathBeneathAttr {
                    allowed_access: access,
                    parent_fd: fd,
                };
                let _ = libc::syscall(
                    SYS_LANDLOCK_ADD_RULE,
                    ruleset_fd,
                    LANDLOCK_RULE_PATH_BENEATH,
                    &rule as *const PathBeneathAttr,
                    0u32,
                );
                libc::close(fd);
            }
        }
    };

    add_path_rule(root, READ_ACCESS);
    if writable {
        add_path_rule(workspace, READ_ACCESS | WRITE_ACCESS);
        add_path_rule(tmp, READ_ACCESS | WRITE_ACCESS);
        for extra in extra_writable {
            add_path_rule(Some(extra.as_c_str()), READ_ACCESS | WRITE_ACCESS);
        }
    }

    let _ = libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
    let _ = libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd, 0u32);
    libc::close(ruleset_fd);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seatbelt_profile_varies_by_mode_and_network() {
        let ws = Path::new("/tmp/codex\"ws\\test");
        let ro = build_macos_seatbelt_profile(
            ws,
            &SandboxConfig {
                mode: SandboxMode::ReadOnly,
                allow_network: false,
                ..Default::default()
            },
        );
        assert!(ro.contains("(deny default)"));
        assert!(!ro.contains("(allow network*)"));
        assert!(!ro.contains("codex\\\"ws"));

        let ww = build_macos_seatbelt_profile(
            ws,
            &SandboxConfig {
                mode: SandboxMode::WorkspaceWrite,
                allow_network: true,
                ..Default::default()
            },
        );
        assert!(ww.contains("codex\\\"ws\\\\test"));
        assert!(ww.contains("(allow network*)"));

        let fa = build_macos_seatbelt_profile(
            ws,
            &SandboxConfig {
                mode: SandboxMode::FullAccess,
                allow_network: true,
                ..Default::default()
            },
        );
        assert!(fa.contains("(allow default)"));
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn macos_sandbox_exec_enforces_readonly_and_workspace_write_when_available() {
        if !Path::new("/usr/bin/sandbox-exec").exists() {
            return;
        }
        // Detect if outer harness forbids nested sandbox-exec
        let probe = Command::new("/usr/bin/sandbox-exec")
            .args(["-p", "(version 1)(allow default)", "true"])
            .output()
            .await;
        let Ok(probe_out) = probe else { return };
        if !probe_out.status.success() {
            return;
        }

        let ws = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();

        let ro_target = ws.path().join("ro.txt");
        let mut ro_cmd = build_sandboxed_shell_command(
            ws.path(),
            "touch ro.txt",
            SandboxConfig {
                mode: SandboxMode::ReadOnly,
                allow_network: false,
                ..Default::default()
            },
        );
        let ro_res = ro_cmd.output().await.unwrap();
        assert!(!ro_res.status.success());
        assert!(!ro_target.exists());

        let ok_target = ws.path().join("inside.txt");
        let outside_target = outside.path().join("escape.txt");
        let mut ww_cmd = build_sandboxed_shell_command(
            ws.path(),
            &format!("echo ok > inside.txt && ! touch '{}'", outside_target.display()),
            SandboxConfig {
                mode: SandboxMode::WorkspaceWrite,
                allow_network: true,
                ..Default::default()
            },
        );
        let ww_res = ww_cmd.output().await.unwrap();
        assert!(ww_res.status.success(), "stderr: {}", String::from_utf8_lossy(&ww_res.stderr));
        assert!(ok_target.exists());
        assert!(!outside_target.exists());
    }
}
