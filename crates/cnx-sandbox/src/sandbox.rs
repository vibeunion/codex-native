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

#[cfg(target_os = "linux")]
fn linux_bwrap_usable() -> bool {
    static USABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *USABLE.get_or_init(|| {
        has_command_in_path("bwrap")
            && std::process::Command::new("bwrap")
                .args(["--ro-bind", "/", "/", "true"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
    })
}

pub const DEFAULT_SANDBOX_IMAGE: &str = "ubuntu:24.04";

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
        .unwrap_or_else(|| DEFAULT_SANDBOX_IMAGE.into())
}

pub fn resolve_windows_sandbox_enforcement(
    config: &SandboxConfig,
    container_runtime: Option<&str>,
) -> SandboxEnforcement {
    if config.mode == SandboxMode::FullAccess {
        return SandboxEnforcement::FullAccessDisabled;
    }
    if config.backend == SandboxBackend::EphemeralContainer {
        if let Some(runtime) = container_runtime {
            return SandboxEnforcement::EphemeralContainer {
                runtime: runtime.to_string(),
                image: default_ephemeral_container_image(config),
            };
        }
        return SandboxEnforcement::UnrestrictedFallback {
            reason: "Container backend requested, but neither docker nor podman is installed"
                .into(),
        };
    }
    SandboxEnforcement::WindowsRestrictedProcess
}

pub fn detect_sandbox_enforcement(config: SandboxConfig) -> SandboxEnforcement {
    if config.mode == SandboxMode::FullAccess {
        return SandboxEnforcement::FullAccessDisabled;
    }
    if config.backend == SandboxBackend::EphemeralContainer {
        if let Some(runtime) = crate::container_runtime::detect_container_runtime() {
            return SandboxEnforcement::EphemeralContainer {
                runtime: runtime.to_string(),
                image: default_ephemeral_container_image(&config),
            };
        }
        return SandboxEnforcement::UnrestrictedFallback {
            reason: "Container backend requested, but neither docker nor podman is installed"
                .into(),
        };
    }
    #[cfg(target_os = "macos")]
    {
        if Path::new("/usr/bin/sandbox-exec").exists() {
            return SandboxEnforcement::MacOsSeatbelt;
        }
        if config.backend == SandboxBackend::Auto {
            if let Some(runtime) = crate::container_runtime::detect_container_runtime() {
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
        if linux_bwrap_usable() {
            return SandboxEnforcement::LinuxBubblewrap;
        }
        if linux_kernel_supports_landlock()
            && cfg!(any(
                target_arch = "x86_64",
                target_arch = "aarch64",
                target_arch = "loongarch64",
                target_arch = "riscv64"
            ))
            && config.allow_network
        {
            return SandboxEnforcement::LinuxLandlock;
        }
        if config.backend == SandboxBackend::Auto {
            if let Some(runtime) = crate::container_runtime::detect_container_runtime() {
                return SandboxEnforcement::EphemeralContainer {
                    runtime: runtime.to_string(),
                    image: default_ephemeral_container_image(&config),
                };
            }
        }
        let reason = if linux_kernel_supports_landlock() && !config.allow_network {
            "Linux Landlock LSM cannot isolate network without bwrap or container runtime"
        } else {
            "Neither bwrap nor supported kernel Landlock LSM is active"
        };
        return SandboxEnforcement::UnrestrictedFallback {
            reason: reason.into(),
        };
    }
    #[cfg(target_os = "windows")]
    {
        return resolve_windows_sandbox_enforcement(&config, None);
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
        SandboxEnforcement::FullAccessDisabled => if chinese {
            "未启用隔离 (Full Access)"
        } else {
            "Unrestricted (Full Access)"
        }
        .into(),
        SandboxEnforcement::MacOsSeatbelt => if chinese {
            "macOS Seatbelt 强制隔离"
        } else {
            "macOS Seatbelt enforced"
        }
        .into(),
        SandboxEnforcement::LinuxBubblewrap => if chinese {
            "Linux Bubblewrap 强制隔离"
        } else {
            "Linux Bubblewrap enforced"
        }
        .into(),
        SandboxEnforcement::LinuxLandlock => if chinese {
            "Linux Landlock LSM 强制隔离"
        } else {
            "Linux Landlock LSM enforced"
        }
        .into(),
        SandboxEnforcement::WindowsRestrictedProcess => if chinese {
            "Windows 受限进程隔离"
        } else {
            "Windows Restricted Process"
        }
        .into(),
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

fn push_unique_path(out: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !out.contains(&candidate) {
        out.push(candidate);
    }
}

/// Collects sensitive workspace metadata paths (`.git/hooks`, `.git/config`, `.codex`) across
/// both raw and canonical/symlinked roots, including Git worktree `gitdir:` targets and parent
/// `commondir` repositories (`#64415, #64829, #66576`), so sandboxed commands and resumed
/// subagent workers cannot tamper with Git hooks, Git config, or `.codex` trust/hook policies.
pub fn protected_workspace_metadata_subpaths(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut bases = vec![root.to_path_buf()];
    let canon = canonical_or_raw(root);
    if canon != root {
        bases.push(canon);
    }
    for base in bases {
        for rel in [".git/hooks", ".git/config", ".codex"] {
            let p = base.join(rel);
            push_unique_path(&mut out, p.clone());
            if let Ok(pc) = std::fs::canonicalize(&p) {
                push_unique_path(&mut out, pc);
            }
        }
        let dot_git = base.join(".git");
        if dot_git.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&dot_git) {
                if let Some(gitdir_raw) = raw
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("gitdir:"))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let gitdir_path = if Path::new(gitdir_raw).is_absolute() {
                        PathBuf::from(gitdir_raw)
                    } else {
                        base.join(gitdir_raw)
                    };
                    let gitdir = canonical_or_raw(&gitdir_path);
                    for rel in ["hooks", "config"] {
                        push_unique_path(&mut out, gitdir.join(rel));
                    }
                    let commondir_file = gitdir.join("commondir");
                    if let Ok(common_raw) = std::fs::read_to_string(&commondir_file) {
                        let common_trimmed = common_raw.trim();
                        if !common_trimmed.is_empty() {
                            let common_path = if Path::new(common_trimmed).is_absolute() {
                                PathBuf::from(common_trimmed)
                            } else {
                                gitdir.join(common_trimmed)
                            };
                            let common_canon = canonical_or_raw(&common_path);
                            for rel in ["hooks", "config"] {
                                push_unique_path(&mut out, common_canon.join(rel));
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

fn collect_all_protected_metadata_subpaths(
    workspace_dir: &Path,
    config: &SandboxConfig,
) -> Vec<PathBuf> {
    let mut protected = protected_workspace_metadata_subpaths(workspace_dir);
    for root in &config.writable_roots {
        for p in protected_workspace_metadata_subpaths(root) {
            push_unique_path(&mut protected, p);
        }
    }
    protected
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

        let protected = collect_all_protected_metadata_subpaths(workspace_dir, config);
        if !protected.is_empty() {
            let mut deny_rule = String::from("(deny file-write*");
            for meta_path in protected {
                let escaped = escape_sbpl_string(&meta_path.to_string_lossy());
                deny_rule.push_str(&format!(" (subpath \"{escaped}\") (literal \"{escaped}\")"));
            }
            deny_rule.push(')');
            rules.push(deny_rule);
        }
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

#[cfg(not(target_os = "windows"))]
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
    let safe_image =
        if crate::ssh_bridge::validate_safe_cli_value(image.trim(), "container_image", false)
            .is_ok()
            && !image.trim().is_empty()
        {
            image.trim()
        } else {
            DEFAULT_SANDBOX_IMAGE
        };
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
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--pids-limit=256",
        "--memory=2g",
        "-v",
        &format!("{}:{}:{}", ws.display(), ws.display(), mode_flag),
    ]);
    for root in &config.writable_roots {
        let rc = canonical_or_raw(root);
        if rc.exists() {
            cmd.args([
                "-v",
                &format!("{}:{}:{}", rc.display(), rc.display(), mode_flag),
            ]);
        }
    }
    if config.mode == SandboxMode::WorkspaceWrite {
        for meta_path in collect_all_protected_metadata_subpaths(workspace_dir, config) {
            if meta_path.exists() {
                let mc = canonical_or_raw(&meta_path);
                cmd.args(["-v", &format!("{}:{}:ro", mc.display(), mc.display())]);
            }
        }
    }
    cmd.args(["-w", &ws.to_string_lossy()]);
    if !config.allow_network {
        cmd.args(["--network", "none"]);
    }
    cmd.args([safe_image, "sh", "-c", command_str]);
    cmd
}

pub fn build_ephemeral_container_direct_command(
    workspace_dir: &Path,
    direct: &crate::brush_shell::DirectCommandSpec,
    config: &SandboxConfig,
    runtime: &str,
    image: &str,
) -> Command {
    let safe_image =
        if crate::ssh_bridge::validate_safe_cli_value(image.trim(), "container_image", false)
            .is_ok()
            && !image.trim().is_empty()
        {
            image.trim()
        } else {
            DEFAULT_SANDBOX_IMAGE
        };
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
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--pids-limit=256",
        "--memory=2g",
        "-v",
        &format!("{}:{}:{}", ws.display(), ws.display(), mode_flag),
    ]);
    for root in &config.writable_roots {
        let rc = canonical_or_raw(root);
        if rc.exists() {
            cmd.args([
                "-v",
                &format!("{}:{}:{}", rc.display(), rc.display(), mode_flag),
            ]);
        }
    }
    if config.mode == SandboxMode::WorkspaceWrite {
        for meta_path in collect_all_protected_metadata_subpaths(workspace_dir, config) {
            if meta_path.exists() {
                let mc = canonical_or_raw(&meta_path);
                cmd.args(["-v", &format!("{}:{}:ro", mc.display(), mc.display())]);
            }
        }
    }
    cmd.args(["-w", &ws.to_string_lossy()]);
    if !config.allow_network {
        cmd.args(["--network", "none"]);
    }
    cmd.arg(safe_image).arg(&direct.program).args(&direct.args);
    cmd
}

pub fn build_sandboxed_shell_command(
    workspace_dir: &Path,
    command_str: &str,
    config: SandboxConfig,
) -> Command {
    build_sandboxed_shell_command_with_proxy(workspace_dir, command_str, config, None)
}

pub fn build_sandboxed_direct_command(
    workspace_dir: &Path,
    direct: &crate::brush_shell::DirectCommandSpec,
    config: SandboxConfig,
) -> Command {
    build_sandboxed_direct_command_with_proxy(workspace_dir, direct, config, None)
}

#[cfg(target_os = "windows")]
pub use crate::windows_sandbox::{
    apply_windows_cmd_invocation, build_windows_brush_shell_command, build_windows_cmd_command,
    build_windows_direct_command,
};
pub use crate::windows_sandbox::{windows_cmd_invocation_tail, windows_cmd_raw_command_arg};

pub fn build_sandboxed_shell_command_with_proxy(
    workspace_dir: &Path,
    command_str: &str,
    config: SandboxConfig,
    proxy_port: Option<u16>,
) -> Command {
    if config.mode == SandboxMode::FullAccess {
        #[cfg(unix)]
        {
            let mut cmd = Command::new("/bin/sh");
            cmd.arg("-c").arg(command_str).current_dir(workspace_dir);
            return cmd;
        }
        #[cfg(target_os = "windows")]
        {
            return crate::windows_sandbox::build_windows_brush_shell_command(
                workspace_dir,
                command_str,
            );
        }
        #[cfg(not(any(unix, target_os = "windows")))]
        {
            let mut cmd = Command::new("sh");
            cmd.arg("-c").arg(command_str).current_dir(workspace_dir);
            return cmd;
        }
    }

    if let SandboxEnforcement::EphemeralContainer {
        ref runtime,
        ref image,
    } = detect_sandbox_enforcement(config.clone())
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
        if config.allow_network {
            inject_local_proxy_env(&mut cmd, proxy_port);
        }
        return cmd;
    }

    #[cfg(target_os = "linux")]
    if linux_bwrap_usable() {
        let ws = canonical_or_raw(workspace_dir);
        let ws_str = ws.to_string_lossy().to_string();
        let mut cmd = Command::new("bwrap");
        cmd.args([
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
        ]);
        if config.mode == SandboxMode::WorkspaceWrite {
            cmd.args(["--bind", &ws_str, &ws_str]);
            for root in &config.writable_roots {
                let rc = canonical_or_raw(root);
                if rc.exists() {
                    let rs = rc.to_string_lossy().to_string();
                    cmd.args(["--bind", &rs, &rs]);
                }
            }
            for meta_path in collect_all_protected_metadata_subpaths(workspace_dir, &config) {
                if meta_path.exists() {
                    let ms = canonical_or_raw(&meta_path).to_string_lossy().to_string();
                    cmd.args(["--ro-bind", &ms, &ms]);
                }
            }
        }
        if !config.allow_network {
            cmd.arg("--unshare-net");
        } else {
            inject_local_proxy_env(&mut cmd, proxy_port);
            #[cfg(any(
                target_arch = "x86_64",
                target_arch = "aarch64",
                target_arch = "loongarch64",
                target_arch = "riscv64"
            ))]
            if proxy_port.is_some() && linux_kernel_supports_landlock() {
                unsafe {
                    cmd.pre_exec(move || apply_linux_landlock_net_only(true, proxy_port));
                }
            }
        }
        cmd.args(["--", "sh", "-c", command_str])
            .current_dir(workspace_dir);
        return cmd;
    }

    #[cfg(target_os = "linux")]
    if linux_kernel_supports_landlock() {
        let ws = canonical_or_raw(workspace_dir);
        let writable = config.mode == SandboxMode::WorkspaceWrite;
        if writable {
            if let Some(protected) =
                crate::command_guard::command_writes_protected_metadata(command_str)
            {
                let mut blocked = Command::new("sh");
                blocked
                    .arg("-c")
                    .arg(format!(
                        "printf 'Sandbox blocked write to protected metadata (%s)\n' '{}' >&2; exit 126",
                        protected
                    ))
                    .current_dir(workspace_dir);
                return blocked;
            }
        }
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(command_str).current_dir(workspace_dir);
        if config.allow_network {
            inject_local_proxy_env(&mut cmd, proxy_port);
        }
        let allow_net = config.allow_network;
        #[cfg(any(
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "loongarch64",
            target_arch = "riscv64"
        ))]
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
                    allow_net,
                    proxy_port,
                )
            });
        }
        return cmd;
    }

    #[cfg(target_os = "windows")]
    {
        let level = match config.mode {
            SandboxMode::ReadOnly => crate::windows_sandbox::WindowsRestrictionLevel::ReadOnly,
            SandboxMode::WorkspaceWrite => {
                crate::windows_sandbox::WindowsRestrictionLevel::WorkspaceWrite
            }
            SandboxMode::FullAccess => crate::windows_sandbox::WindowsRestrictionLevel::FullAccess,
        };
        crate::windows_sandbox::build_windows_restricted_command(
            workspace_dir,
            command_str,
            level,
            config.allow_network,
            &config.writable_roots,
            proxy_port,
        )
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (has_command_in_path, proxy_port);
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(command_str).current_dir(workspace_dir);
        cmd
    }
}

pub fn build_sandboxed_direct_command_with_proxy(
    workspace_dir: &Path,
    direct: &crate::brush_shell::DirectCommandSpec,
    config: SandboxConfig,
    proxy_port: Option<u16>,
) -> Command {
    if config.mode == SandboxMode::FullAccess {
        #[cfg(unix)]
        {
            let mut cmd = Command::new(&direct.program);
            cmd.args(&direct.args).current_dir(workspace_dir);
            return cmd;
        }
        #[cfg(target_os = "windows")]
        {
            return crate::windows_sandbox::build_windows_direct_command(workspace_dir, direct);
        }
        #[cfg(not(any(unix, target_os = "windows")))]
        {
            let mut cmd = Command::new(&direct.program);
            cmd.args(&direct.args).current_dir(workspace_dir);
            return cmd;
        }
    }

    if let SandboxEnforcement::EphemeralContainer {
        ref runtime,
        ref image,
    } = detect_sandbox_enforcement(config.clone())
    {
        return build_ephemeral_container_direct_command(
            workspace_dir,
            direct,
            &config,
            runtime,
            image,
        );
    }

    #[cfg(target_os = "macos")]
    if Path::new("/usr/bin/sandbox-exec").exists() {
        let profile = build_macos_seatbelt_profile_with_proxy(workspace_dir, &config, proxy_port);
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.arg("-p").arg(profile);
        if direct.program.starts_with('-') {
            cmd.arg("--");
        }
        cmd.arg(&direct.program)
            .args(&direct.args)
            .current_dir(workspace_dir);
        if config.mode == SandboxMode::WorkspaceWrite {
            cmd.env("TMPDIR", "/tmp");
        }
        if config.allow_network {
            inject_local_proxy_env(&mut cmd, proxy_port);
        }
        return cmd;
    }

    #[cfg(target_os = "linux")]
    if linux_bwrap_usable() {
        let ws = canonical_or_raw(workspace_dir);
        let ws_str = ws.to_string_lossy().to_string();
        let mut cmd = Command::new("bwrap");
        cmd.args([
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
        ]);
        if config.mode == SandboxMode::WorkspaceWrite {
            cmd.args(["--bind", &ws_str, &ws_str]);
            for root in &config.writable_roots {
                let rc = canonical_or_raw(root);
                if rc.exists() {
                    let rs = rc.to_string_lossy().to_string();
                    cmd.args(["--bind", &rs, &rs]);
                }
            }
            for meta_path in collect_all_protected_metadata_subpaths(workspace_dir, &config) {
                if meta_path.exists() {
                    let ms = canonical_or_raw(&meta_path).to_string_lossy().to_string();
                    cmd.args(["--ro-bind", &ms, &ms]);
                }
            }
        }
        if !config.allow_network {
            cmd.arg("--unshare-net");
        } else {
            inject_local_proxy_env(&mut cmd, proxy_port);
            #[cfg(any(
                target_arch = "x86_64",
                target_arch = "aarch64",
                target_arch = "loongarch64",
                target_arch = "riscv64"
            ))]
            if proxy_port.is_some() && linux_kernel_supports_landlock() {
                unsafe {
                    cmd.pre_exec(move || apply_linux_landlock_net_only(true, proxy_port));
                }
            }
        }
        cmd.arg("--")
            .arg(&direct.program)
            .args(&direct.args)
            .current_dir(workspace_dir);
        return cmd;
    }

    #[cfg(target_os = "linux")]
    if linux_kernel_supports_landlock() {
        let ws = canonical_or_raw(workspace_dir);
        let writable = config.mode == SandboxMode::WorkspaceWrite;
        if writable {
            let synth = std::iter::once(direct.program.as_str())
                .chain(direct.args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(protected) = crate::command_guard::command_writes_protected_metadata(&synth)
            {
                let mut blocked = Command::new("sh");
                blocked
                    .arg("-c")
                    .arg(format!(
                        "printf 'Sandbox blocked write to protected metadata (%s)\n' '{}' >&2; exit 126",
                        protected
                    ))
                    .current_dir(workspace_dir);
                return blocked;
            }
        }
        let mut cmd = Command::new(&direct.program);
        cmd.args(&direct.args).current_dir(workspace_dir);
        if config.allow_network {
            inject_local_proxy_env(&mut cmd, proxy_port);
        }
        let allow_net = config.allow_network;
        #[cfg(any(
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "loongarch64",
            target_arch = "riscv64"
        ))]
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
                    allow_net,
                    proxy_port,
                )
            });
        }
        return cmd;
    }

    #[cfg(target_os = "windows")]
    {
        let level = match config.mode {
            SandboxMode::ReadOnly => crate::windows_sandbox::WindowsRestrictionLevel::ReadOnly,
            SandboxMode::WorkspaceWrite => {
                crate::windows_sandbox::WindowsRestrictionLevel::WorkspaceWrite
            }
            SandboxMode::FullAccess => crate::windows_sandbox::WindowsRestrictionLevel::FullAccess,
        };
        crate::windows_sandbox::build_windows_restricted_direct_command(
            workspace_dir,
            direct,
            level,
            config.allow_network,
            &config.writable_roots,
            proxy_port,
        )
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (has_command_in_path, proxy_port);
        let mut cmd = Command::new(&direct.program);
        cmd.args(&direct.args).current_dir(workspace_dir);
        cmd
    }
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) fn inject_local_proxy_env(cmd: &mut Command, proxy_port: Option<u16>) {
    if let Some(port) = proxy_port {
        let proxy_url = format!("http://127.0.0.1:{port}");
        cmd.env("HTTP_PROXY", &proxy_url)
            .env("HTTPS_PROXY", &proxy_url)
            .env("ALL_PROXY", &proxy_url)
            .env("http_proxy", &proxy_url)
            .env("https_proxy", &proxy_url)
            .env("all_proxy", &proxy_url);
    }
}

pub fn apply_env_policy_preserving_sandbox(
    cmd: &mut Command,
    policy: &cnx_providers::codex_config::CodexShellEnvPolicy,
) {
    if policy.is_default() {
        return;
    }
    let preserved_sandbox_envs: Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> = cmd
        .as_std()
        .get_envs()
        .map(|(k, v)| (k.to_os_string(), v.map(|val| val.to_os_string())))
        .collect();
    if policy.inherit.is_none() && policy.include_only.is_empty() && policy.exclude.is_empty() {
        cmd.envs(&policy.set);
    } else {
        let resolved = policy.resolve_env(std::env::vars());
        cmd.env_clear();
        cmd.envs(&resolved);
    }
    for (k, v_opt) in preserved_sandbox_envs {
        match v_opt {
            Some(v) => {
                cmd.env(k, v);
            }
            None => {
                cmd.env_remove(k);
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct LandlockRulesetAttrV4 {
    handled_access_fs: u64,
    handled_access_net: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct LandlockNetPortAttr {
    allowed_access: u64,
    port: u64,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const LANDLOCK_CREATE_RULESET_VERSION_FLAG: u32 = 1 << 0;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const LANDLOCK_RULE_NET_PORT_KIND: u32 = 2;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const LANDLOCK_ACCESS_NET_BIND_TCP_BIT: u64 = 1 << 0;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const LANDLOCK_ACCESS_NET_CONNECT_TCP_BIT: u64 = 1 << 1;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn compute_landlock_handled_net_access(
    abi_version: i32,
    allow_network: bool,
    proxy_port: Option<u16>,
) -> (u64, Option<u16>) {
    if abi_version < 4 {
        return (0, None);
    }
    if !allow_network {
        return (
            LANDLOCK_ACCESS_NET_BIND_TCP_BIT | LANDLOCK_ACCESS_NET_CONNECT_TCP_BIT,
            None,
        );
    }
    if let Some(port) = proxy_port {
        return (LANDLOCK_ACCESS_NET_CONNECT_TCP_BIT, Some(port));
    }
    (0, None)
}

#[cfg(all(
    target_os = "linux",
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "loongarch64",
        target_arch = "riscv64"
    )
))]
#[cfg(all(
    target_os = "linux",
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "loongarch64",
        target_arch = "riscv64"
    )
))]
unsafe fn apply_linux_landlock_net_only(
    allow_network: bool,
    proxy_port: Option<u16>,
) -> std::io::Result<()> {
    const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
    const SYS_LANDLOCK_ADD_RULE: libc::c_long = 445;
    const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;
    let abi = libc::syscall(
        SYS_LANDLOCK_CREATE_RULESET,
        std::ptr::null::<libc::c_void>(),
        0usize,
        LANDLOCK_CREATE_RULESET_VERSION_FLAG,
    ) as i32;
    let (handled_net, allowed_connect_port) =
        compute_landlock_handled_net_access(abi, allow_network, proxy_port);
    if handled_net == 0 {
        return Ok(());
    }
    let attr = LandlockRulesetAttrV4 {
        handled_access_fs: 0,
        handled_access_net: handled_net,
    };
    let ruleset_fd = libc::syscall(
        SYS_LANDLOCK_CREATE_RULESET,
        &attr as *const LandlockRulesetAttrV4,
        std::mem::size_of::<LandlockRulesetAttrV4>(),
        0u32,
    ) as i32;
    if ruleset_fd < 0 {
        return Ok(());
    }
    if let Some(port) = allowed_connect_port {
        let port_rule = LandlockNetPortAttr {
            allowed_access: LANDLOCK_ACCESS_NET_CONNECT_TCP_BIT,
            port: u64::from(port),
        };
        let rc = libc::syscall(
            SYS_LANDLOCK_ADD_RULE,
            ruleset_fd,
            LANDLOCK_RULE_NET_PORT_KIND,
            &port_rule as *const LandlockNetPortAttr,
            0u32,
        );
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            libc::close(ruleset_fd);
            return Err(err);
        }
    }
    if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
        let err = std::io::Error::last_os_error();
        libc::close(ruleset_fd);
        return Err(err);
    }
    if libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd, 0u32) != 0 {
        let err = std::io::Error::last_os_error();
        libc::close(ruleset_fd);
        return Err(err);
    }
    libc::close(ruleset_fd);
    Ok(())
}

#[cfg(all(
    target_os = "linux",
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "loongarch64",
        target_arch = "riscv64"
    )
))]
unsafe fn apply_linux_landlock(
    root: Option<&std::ffi::CStr>,
    workspace: Option<&std::ffi::CStr>,
    tmp: Option<&std::ffi::CStr>,
    extra_writable: &[std::ffi::CString],
    writable: bool,
    allow_network: bool,
    proxy_port: Option<u16>,
) -> std::io::Result<()> {
    #[repr(C)]
    struct RulesetAttrV1 {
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

    let abi = libc::syscall(
        SYS_LANDLOCK_CREATE_RULESET,
        std::ptr::null::<libc::c_void>(),
        0usize,
        LANDLOCK_CREATE_RULESET_VERSION_FLAG,
    ) as i32;
    let (handled_net, allowed_connect_port) =
        compute_landlock_handled_net_access(abi, allow_network, proxy_port);

    let ruleset_fd = if handled_net != 0 {
        let attr_v4 = LandlockRulesetAttrV4 {
            handled_access_fs: READ_ACCESS | WRITE_ACCESS,
            handled_access_net: handled_net,
        };
        libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            &attr_v4 as *const LandlockRulesetAttrV4,
            std::mem::size_of::<LandlockRulesetAttrV4>(),
            0u32,
        ) as i32
    } else {
        let attr_v1 = RulesetAttrV1 {
            handled_access_fs: READ_ACCESS | WRITE_ACCESS,
        };
        libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            &attr_v1 as *const RulesetAttrV1,
            std::mem::size_of::<RulesetAttrV1>(),
            0u32,
        ) as i32
    };
    if ruleset_fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if let Some(port) = allowed_connect_port {
        let port_rule = LandlockNetPortAttr {
            allowed_access: LANDLOCK_ACCESS_NET_CONNECT_TCP_BIT,
            port: u64::from(port),
        };
        let rc = libc::syscall(
            SYS_LANDLOCK_ADD_RULE,
            ruleset_fd,
            LANDLOCK_RULE_NET_PORT_KIND,
            &port_rule as *const LandlockNetPortAttr,
            0u32,
        );
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            libc::close(ruleset_fd);
            return Err(err);
        }
    }

    let add_path_rule = |path: Option<&std::ffi::CStr>, access: u64| -> std::io::Result<()> {
        if let Some(p) = path {
            let fd = libc::open(p.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let rule = PathBeneathAttr {
                allowed_access: access,
                parent_fd: fd,
            };
            let rc = libc::syscall(
                SYS_LANDLOCK_ADD_RULE,
                ruleset_fd,
                LANDLOCK_RULE_PATH_BENEATH,
                &rule as *const PathBeneathAttr,
                0u32,
            );
            let err = std::io::Error::last_os_error();
            libc::close(fd);
            if rc < 0 {
                return Err(err);
            }
        }
        Ok(())
    };

    if let Err(err) = add_path_rule(root, READ_ACCESS) {
        libc::close(ruleset_fd);
        return Err(err);
    }
    let dev_null_rw = LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE;
    let _ = add_path_rule(Some(c"/dev/null"), dev_null_rw);
    if writable {
        for p in [workspace, tmp] {
            if let Err(err) = add_path_rule(p, READ_ACCESS | WRITE_ACCESS) {
                libc::close(ruleset_fd);
                return Err(err);
            }
        }
        for extra in extra_writable {
            if let Err(err) = add_path_rule(Some(extra.as_c_str()), READ_ACCESS | WRITE_ACCESS) {
                libc::close(ruleset_fd);
                return Err(err);
            }
        }
    }

    if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
        let err = std::io::Error::last_os_error();
        libc::close(ruleset_fd);
        return Err(err);
    }
    if libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd, 0u32) != 0 {
        let err = std::io::Error::last_os_error();
        libc::close(ruleset_fd);
        return Err(err);
    }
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
            &format!(
                "echo ok > inside.txt && ! touch '{}'",
                outside_target.display()
            ),
            SandboxConfig {
                mode: SandboxMode::WorkspaceWrite,
                allow_network: true,
                ..Default::default()
            },
        );
        let ww_res = ww_cmd.output().await.unwrap();
        assert!(
            ww_res.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&ww_res.stderr)
        );
        assert!(ok_target.exists());
        assert!(!outside_target.exists());

        // WorkspaceWrite must block tampering with `.git/hooks`, `.git/config`, `.codex`,
        // and Git worktree `gitdir:` hook/config targets (#64415, #64829, #66576).
        let hooks_dir = ws.path().join(".git/hooks");
        let codex_dir = ws.path().join(".codex");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::fs::create_dir_all(&codex_dir).unwrap();
        std::fs::write(ws.path().join(".git/config"), "[core]\n").unwrap();
        std::fs::write(codex_dir.join("config.toml"), "model = \"safe\"\n").unwrap();

        let mut meta_cmd = build_sandboxed_shell_command(
            ws.path(),
            "! touch .git/hooks/pre-commit && ! sh -c 'echo x >> .git/config' && ! touch .codex/evil.toml",
            SandboxConfig {
                mode: SandboxMode::WorkspaceWrite,
                allow_network: false,
                ..Default::default()
            },
        );
        let meta_res = meta_cmd.output().await.unwrap();
        assert!(
            meta_res.status.success(),
            "metadata write should be denied by Seatbelt; stderr: {}",
            String::from_utf8_lossy(&meta_res.stderr)
        );
        assert!(!hooks_dir.join("pre-commit").exists());
        assert!(!codex_dir.join("evil.toml").exists());

        // Worktree `.git` file pointing to an external `gitdir:` must also protect target hooks/config.
        let wt = tempfile::tempdir().unwrap();
        let main_git = tempfile::tempdir().unwrap();
        let wt_gitdir = main_git.path().join("worktrees/worker-1");
        std::fs::create_dir_all(wt_gitdir.join("hooks")).unwrap();
        std::fs::create_dir_all(main_git.path().join("hooks")).unwrap();
        std::fs::write(wt_gitdir.join("commondir"), "../..\n").unwrap();
        std::fs::write(
            wt.path().join(".git"),
            format!("gitdir: {}\n", wt_gitdir.display()),
        )
        .unwrap();
        let mut wt_cmd = build_sandboxed_shell_command(
            wt.path(),
            &format!(
                "echo ok > wt_ok.txt && ! touch '{}' && ! touch '{}'",
                wt_gitdir.join("hooks/post-checkout").display(),
                main_git.path().join("hooks/pre-push").display()
            ),
            SandboxConfig {
                mode: SandboxMode::WorkspaceWrite,
                allow_network: false,
                ..Default::default()
            },
        );
        let wt_res = wt_cmd.output().await.unwrap();
        assert!(
            wt_res.status.success(),
            "worktree gitdir hooks must be write-protected; stderr: {}",
            String::from_utf8_lossy(&wt_res.stderr)
        );
        assert!(wt.path().join("wt_ok.txt").exists());
        assert!(!wt_gitdir.join("hooks/post-checkout").exists());
        assert!(!main_git.path().join("hooks/pre-push").exists());
    }

    #[test]
    fn windows_sandbox_enforcement_uses_native_restricted_process_by_default() {
        let auto_cfg = SandboxConfig {
            mode: SandboxMode::WorkspaceWrite,
            backend: SandboxBackend::Auto,
            ..Default::default()
        };
        assert_eq!(
            resolve_windows_sandbox_enforcement(&auto_cfg, None),
            SandboxEnforcement::WindowsRestrictedProcess
        );

        let native_ro = SandboxConfig {
            mode: SandboxMode::ReadOnly,
            backend: SandboxBackend::NativeOs,
            allow_network: false,
            ..Default::default()
        };
        assert_eq!(
            resolve_windows_sandbox_enforcement(&native_ro, None),
            SandboxEnforcement::WindowsRestrictedProcess
        );

        let container_cfg = SandboxConfig {
            mode: SandboxMode::WorkspaceWrite,
            backend: SandboxBackend::EphemeralContainer,
            ..Default::default()
        };
        assert_eq!(
            resolve_windows_sandbox_enforcement(&container_cfg, Some("docker")),
            SandboxEnforcement::EphemeralContainer {
                runtime: "docker".into(),
                image: DEFAULT_SANDBOX_IMAGE.into(),
            }
        );
        assert!(matches!(
            resolve_windows_sandbox_enforcement(&container_cfg, None),
            SandboxEnforcement::UnrestrictedFallback { .. }
        ));

        let full_cfg = SandboxConfig {
            mode: SandboxMode::FullAccess,
            backend: SandboxBackend::Auto,
            ..Default::default()
        };
        assert_eq!(
            resolve_windows_sandbox_enforcement(&full_cfg, None),
            SandboxEnforcement::FullAccessDisabled
        );
    }

    #[test]
    fn ephemeral_container_sanitizes_flag_like_image_and_hardens_flags() {
        let ws = std::env::temp_dir();
        let cfg = SandboxConfig::default();
        let cmd = build_ephemeral_container_command(&ws, "id", &cfg, "docker", "--privileged");
        let args: Vec<String> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(!args.contains(&"--privileged".to_string()));
        assert!(args.contains(&DEFAULT_SANDBOX_IMAGE.to_string()));
        assert!(args.contains(&"--cap-drop=ALL".to_string()));
        assert!(args.contains(&"--pids-limit=256".to_string()));
    }

    #[test]
    fn windows_cmd_raw_command_arg_preserves_inner_quotes_for_spaced_paths() {
        let single_quoted =
            windows_cmd_raw_command_arg(r#"python "D:\AppData\Codex Native\ls.py""#);
        assert_eq!(single_quoted, r#""python "D:\AppData\Codex Native\ls.py"""#);
        assert!(!single_quoted.contains(r#"\""#));

        let multi_quoted = windows_cmd_raw_command_arg(
            r#""C:\Program Files\Python\python.exe" "D:\AppData\Codex Native\ls.py""#,
        );
        assert_eq!(
            multi_quoted,
            r#"""C:\Program Files\Python\python.exe" "D:\AppData\Codex Native\ls.py"""#
        );
        assert!(!multi_quoted.contains(r#"\""#));
    }

    #[test]
    fn windows_cmd_tail_does_not_msvcrt_escape_simple_python_commands() {
        // A bare `python ls.py` has nothing for MSVCRT to escape. Exit code 2
        // with empty output is Python's own status (missing script or
        // `sys.exit(2)`), not cmd quote stripping.
        let tail = windows_cmd_invocation_tail("python ls.py");
        assert_eq!(tail, r#"/D /S /C "python ls.py""#);
        assert!(!tail.contains('\\'));

        let quoted = windows_cmd_invocation_tail(r#"python "D:\AppData\Codex Native\ls.py""#);
        assert_eq!(
            quoted,
            r#"/D /S /C "python "D:\AppData\Codex Native\ls.py"""#
        );
        assert!(!quoted.contains(r#"\""#));
    }

    #[tokio::test]
    async fn direct_command_spawns_without_shell_expansion() {
        let ws = tempfile::tempdir().unwrap();
        let spec = if cfg!(windows) {
            crate::brush_shell::DirectCommandSpec::new(
                "cmd.exe",
                vec![
                    "/d".into(),
                    "/c".into(),
                    "echo".into(),
                    "literal && $NOT_EXPANDED".into(),
                ],
            )
            .unwrap()
        } else {
            crate::brush_shell::DirectCommandSpec::new(
                "printf",
                vec!["%s".into(), "literal && $NOT_EXPANDED".into()],
            )
            .unwrap()
        };
        let mut cmd = build_sandboxed_direct_command(
            ws.path(),
            &spec,
            SandboxConfig {
                mode: SandboxMode::FullAccess,
                allow_network: false,
                ..Default::default()
            },
        );
        let out = cmd.output().await.unwrap();
        assert!(out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("literal && $NOT_EXPANDED"),
            "stdout={stdout}"
        );
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_direct_and_shell_execute_quoted_path_with_spaces() {
        let root = tempfile::tempdir().unwrap();
        let spaced_dir = root.path().join("Codex Native");
        std::fs::create_dir_all(&spaced_dir).unwrap();
        let script = spaced_dir.join("hello.cmd");
        std::fs::write(&script, "@echo off\r\necho space-path-ok\r\n").unwrap();

        let direct = crate::brush_shell::DirectCommandSpec::new(
            script.to_string_lossy().into_owned(),
            Vec::new(),
        )
        .unwrap();
        let mut cmd = build_sandboxed_direct_command(
            root.path(),
            &direct,
            SandboxConfig {
                mode: SandboxMode::WorkspaceWrite,
                allow_network: false,
                ..Default::default()
            },
        );
        let output = cmd.output().await.unwrap();
        assert!(
            output.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("space-path-ok"), "stdout: {stdout}");
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_direct_argv_and_brush_coreutils_runtime_smoke() {
        crate::windows_sandbox::prepend_bundled_windows_coreutils_to_process_path(&[]);
        let root = tempfile::tempdir().unwrap();
        let shim_dir = root.path().join("Direct Tools");
        std::fs::create_dir_all(&shim_dir).unwrap();
        let echo_shim = shim_dir.join("echo-arg.cmd");
        std::fs::write(
            &echo_shim,
            "@echo off\r\nset \"arg1=%~1\"\r\nsetlocal EnableDelayedExpansion\r\necho arg1=[!arg1!]\r\n",
        )
        .unwrap();

        // 1. Direct `argv` onto `.cmd` shim with shell metacharacters & unexpanded env tokens
        let direct_shim = crate::brush_shell::DirectCommandSpec::new(
            echo_shim.to_string_lossy().into_owned(),
            vec!["alpha & beta".into(), "spaced \"quote\" item".into()],
        )
        .unwrap();
        let mut shim_cmd = build_sandboxed_direct_command(
            root.path(),
            &direct_shim,
            SandboxConfig {
                mode: SandboxMode::WorkspaceWrite,
                allow_network: false,
                ..Default::default()
            },
        );
        let shim_out = shim_cmd.output().await.unwrap();
        assert!(
            shim_out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&shim_out.stderr)
        );
        let shim_stdout = String::from_utf8_lossy(&shim_out.stdout);
        assert!(
            shim_stdout.contains("arg1=[alpha & beta]"),
            "stdout: {shim_stdout}"
        );

        // 2. Embedded `brush` Bash + bundled Microsoft Coreutils (`cat`, `ls`) + `grep`
        if crate::windows_sandbox::resolve_self_hosted_shell_executable().is_some() {
            let config = || SandboxConfig {
                mode: SandboxMode::WorkspaceWrite,
                allow_network: false,
                ..Default::default()
            };
            let cases = [
                (
                    "write",
                    "set -euo pipefail; printf 'pear\\napple\\npear\\n' > items.txt",
                ),
                ("cat", "set -euo pipefail; cat items.txt"),
                ("grep", "set -euo pipefail; grep -n 'pear' items.txt"),
                ("ls", "set -euo pipefail; ls items.txt"),
                ("builtin_pipe", "set -o pipefail; true | true"),
                ("external_pipe", "set -euo pipefail; cat items.txt | cat"),
                (
                    "pipeline",
                    "set -euo pipefail; cat items.txt | grep -n 'pear' && ls items.txt",
                ),
            ];
            let mut pipeline_stdout = String::new();
            for (label, script) in cases {
                let mut brush_cmd = build_sandboxed_shell_command(root.path(), script, config());
                let brush_out = brush_cmd.output().await.unwrap();
                let stdout = String::from_utf8_lossy(&brush_out.stdout);
                let stderr = String::from_utf8_lossy(&brush_out.stderr);
                assert!(
                    brush_out.status.success(),
                    "{label} failed (status={:?}): stdout={stdout} stderr={stderr}",
                    brush_out.status
                );
                if label == "pipeline" {
                    pipeline_stdout = stdout.into_owned();
                }
            }
            assert!(
                pipeline_stdout.contains("1:pear"),
                "stdout: {pipeline_stdout}"
            );
            assert!(
                pipeline_stdout.contains("3:pear"),
                "stdout: {pipeline_stdout}"
            );
            assert!(
                pipeline_stdout.contains("items.txt"),
                "stdout: {pipeline_stdout}"
            );
        }
    }

    #[test]
    fn proxy_env_injection_and_env_policy_preserve_sandbox_proxy_vars() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = SandboxConfig {
            mode: SandboxMode::WorkspaceWrite,
            allow_network: true,
            ..Default::default()
        };
        let mut cmd =
            build_sandboxed_shell_command_with_proxy(dir.path(), "true", cfg.clone(), Some(43123));
        inject_local_proxy_env(&mut cmd, Some(43123));

        let mut policy = cnx_providers::codex_config::CodexShellEnvPolicy::default();
        policy
            .set
            .insert("HTTP_PROXY".into(), "override-attempt".into());
        policy.set.insert("CUSTOM_FLAG".into(), "1".into());
        apply_env_policy_preserving_sandbox(&mut cmd, &policy);

        let expected_proxy = format!("{}://127.0.0.1:{}", "http", 43123);
        let envs: std::collections::HashMap<String, String> = cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().to_string(),
                    v?.to_string_lossy().to_string(),
                ))
            })
            .collect();
        assert_eq!(envs.get("HTTP_PROXY"), Some(&expected_proxy));
        assert_eq!(envs.get("HTTPS_PROXY"), Some(&expected_proxy));
        assert_eq!(envs.get("ALL_PROXY"), Some(&expected_proxy));
        assert_eq!(envs.get("CUSTOM_FLAG").map(String::as_str), Some("1"));

        let direct = crate::brush_shell::DirectCommandSpec {
            program: "echo".into(),
            args: vec!["ok".into()],
        };
        let mut direct_cmd =
            build_sandboxed_direct_command_with_proxy(dir.path(), &direct, cfg, Some(43124));
        inject_local_proxy_env(&mut direct_cmd, Some(43124));
        let expected_direct_proxy = format!("{}://127.0.0.1:{}", "http", 43124);
        let direct_envs: std::collections::HashMap<String, String> = direct_cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().to_string(),
                    v?.to_string_lossy().to_string(),
                ))
            })
            .collect();
        assert_eq!(direct_envs.get("HTTPS_PROXY"), Some(&expected_direct_proxy));
    }

    #[test]
    fn landlock_v4_net_ruleset_selection_matches_uapi_abi_thresholds() {
        assert_eq!(std::mem::size_of::<LandlockRulesetAttrV4>(), 16);
        assert_eq!(std::mem::size_of::<LandlockNetPortAttr>(), 16);
        assert_eq!(
            compute_landlock_handled_net_access(3, false, None),
            (0, None)
        );
        assert_eq!(
            compute_landlock_handled_net_access(4, false, None),
            (
                LANDLOCK_ACCESS_NET_BIND_TCP_BIT | LANDLOCK_ACCESS_NET_CONNECT_TCP_BIT,
                None
            )
        );
        assert_eq!(
            compute_landlock_handled_net_access(4, true, Some(18080)),
            (LANDLOCK_ACCESS_NET_CONNECT_TCP_BIT, Some(18080))
        );
        assert_eq!(
            compute_landlock_handled_net_access(5, true, None),
            (0, None)
        );
    }
}
