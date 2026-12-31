#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod cua_env;
pub mod deployment;
pub mod git_env;
pub mod identity;
pub mod paths;
pub mod process;
pub mod relay_api;
pub mod remote_pwa;
pub mod sandbox_api;
pub mod session;
pub mod tool;
pub mod types;
pub mod util;
pub mod workflow;

pub use deployment::{
    classify_ip, fail_closed_action, host_matches_any, host_matches_rule, ip_matches_any_cidr,
    normalize_host, parse_cidr, AuditEnvelope, DeploymentMode, DeploymentPolicy, EgressEvaluation,
    EndpointTrust, FailClosedAction, GatewayModelEntry, IpZone, LifecyclePolicy,
    ManagedGatewayConfig, McpPolicy, ModelPolicy, NetworkMode, NetworkPolicy, PolicyFailureKind,
    SecurityPolicy, SignedPolicyEnvelope, UpdateChannel, CONTROL_PLANE_PROTOCOL_VERSION,
    DEPLOYMENT_POLICY_SCHEMA_VERSION,
};
pub use identity::AppIdentity;
pub use paths::{default_managed_data_dir, resolve_managed_data_dir, user_home_dir};
pub use process::{
    classify_subprocess_exit_code, configure_isolated_companion_command,
    format_subprocess_exit_diagnostic, hide_std_console_window, hide_tokio_console_window,
    SubprocessCrashKind,
};
pub use relay_api::{
    format_relay_bytes, parse_cnxp_license_key, IssueLicenseRequest, IssueLicenseResponse,
    RelayHostControlMsg, RelayQuotaSnapshot, RelayTier, RenewLicenseRequest, RenewLicenseResponse,
    DEFAULT_RELAYD_PORT, WS_CLOSE_CONCURRENCY_EXCEEDED, WS_CLOSE_DEVICE_REVOKED,
    WS_CLOSE_LICENSE_EXPIRED, WS_CLOSE_QUOTA_EXCEEDED,
};
pub use sandbox_api::{CreateRemoteSandboxRequest, RemoteSandboxDiffSnapshot, RemoteSandboxInfo};
pub use session::{
    effective_session_initiator, is_default_new_task_title, next_numbered_fork_title,
    strip_fork_title_suffix, MessageBranchPoint, Session, SessionLifecycleState,
};
pub use tool::{Tool, ToolExecutionOutput, ToolRegistry};
pub use types::{
    AgentEvent, AgentPersonality, AutomationTriggerKind, DlpRedactedEvent, EngineKind,
    HookExecutedEvent, ImageAttachment, LoopGuardTriggeredEvent, Message, MessageSemanticKind,
    ModelConfig, ProviderRateLimitInfo, ProviderRetryEvent, ReasoningEffort, ReplyLanguage, Role,
    SessionInitiator, SessionSource, SidebarSourceFilter, SystemGuardKind, ThemePreference,
    ToolCall, ToolCallFinishedEvent, ToolCallStartedEvent, ToolOutputDeltaEvent, ToolResult,
    TurnProvenance, WireApi, WorkbenchMode,
};
pub use util::{
    clean_session_title_text, contains_ignore_case, new_task_id, unix_timestamp_now,
    validate_json_against_schema,
};
