#[cfg(not(any(feature = "codex-harness", feature = "pi-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or pi-native");

pub mod agent;
pub mod agent_config;
pub mod auth;
pub mod codex_config;
pub mod codex_import;
pub mod compact;
mod delegation;
#[cfg(feature = "codex-harness")]
pub mod harness;
pub mod identity;
pub mod mcp;
pub mod provider;
pub mod rewind;
pub mod runtime;
pub mod session;
pub mod skills;
pub mod tools;
pub mod types;
pub mod workflow;
pub mod workflow_control;
pub mod workspace_context;

pub use agent::{PiAgent, ToolApprovalRequest};
#[cfg(feature = "codex-harness")]
pub use harness::{CodexHarnessServer, JsonRpcRequest, JsonRpcResponse};
pub use identity::AppIdentity;
pub use provider::LlmClient;
pub use runtime::{
    evaluate_tool_policy, EngineSelection, PolicyProfile, RuntimeCapabilities,
    ToolApprovalDecision, ToolPolicyVerdict,
};
pub use session::Session;
pub use skills::{CliExample, Skill, SkillCategory, SkillRegistry};
pub use tools::{Tool, ToolRegistry};
pub use types::{
    AgentEvent, EngineKind, ImageAttachment, Message, ModelConfig, Role, SessionSource, ToolCall,
    ToolResult,
};
