#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod identity;
pub mod paths;
pub mod sandbox_api;
pub mod session;
pub mod tool;
pub mod types;
pub mod util;
pub mod workflow;

pub use identity::AppIdentity;
pub use paths::{default_managed_data_dir, resolve_managed_data_dir, user_home_dir};
pub use sandbox_api::{CreateRemoteSandboxRequest, RemoteSandboxDiffSnapshot, RemoteSandboxInfo};
pub use session::{MessageBranchPoint, Session};
pub use tool::{Tool, ToolExecutionOutput, ToolRegistry};
pub use types::{
    AgentEvent, AgentPersonality, AutomationTriggerKind, EngineKind, ImageAttachment, Message,
    ModelConfig, ProviderRateLimitInfo, ReasoningEffort, Role, SessionSource, ToolCall, ToolResult,
    WireApi,
};
pub use util::{
    contains_ignore_case, new_task_id, unix_timestamp_now, validate_json_against_schema,
};
