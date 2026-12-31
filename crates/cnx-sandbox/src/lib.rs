#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod brush_shell;
pub mod command_guard;
pub mod container_runtime;
pub mod devcontainer;
pub mod encoding;
pub mod network_guard;
pub mod process_manager;
pub mod remote_sandbox;
pub mod sandbox;
mod sed_builtin;
pub mod ssh_bridge;
pub mod windows_sandbox;

pub use brush_shell::{
    extract_command_display_string, parse_shell_or_direct_arguments, run_brush_command_in_memory,
    run_brush_command_with_stdin, BrushRunOutput, DirectCommandSpec, ShellOrDirectCommand,
};
pub use command_guard::{analyze_command_safety, CommandRiskFinding, CommandRiskLevel};
pub use encoding::{decode_process_output, StreamingOutputDecoder};
pub use network_guard::{domain_matches_allowlist, DomainFilterProxy};
pub use process_manager::{ExecCommandOutput, ProcessManager, ProcessSnapshot};
pub use remote_sandbox::{
    builtin_plugin_catalog, register_remote_sandbox_tools, InstalledPluginState, PluginCatalogItem,
    RemoteSandboxClient, RemoteSandboxConfig, REMOTE_SANDBOX_PLUGIN_ID,
};
pub use sandbox::{
    detect_sandbox_enforcement, is_sandbox_degraded, sandbox_status_summary, SandboxBackend,
    SandboxConfig, SandboxEnforcement, SandboxMode,
};
pub use ssh_bridge::{
    close_ssh_control_master, discover_default_ssh_config_hosts, discover_ssh_config_hosts,
    normalize_remote_workspace_path, register_direct_remote_tools, DirectRemoteConfig,
    DirectRemoteMode, SshHostEntry,
};
pub use windows_sandbox::{
    enable_self_hosted_windows_sandbox, is_self_hosted_windows_sandbox_enabled,
    maybe_run_windows_sandbox_helper_from_args, prepend_bundled_windows_coreutils_to_process_path,
    WINDOWS_BRUSH_SHELL_ARG, WINDOWS_SANDBOX_HELPER_ARG,
};
