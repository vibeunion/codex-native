#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemePreference {
    Auto,
    #[default]
    Light,
    Dark,
}

pub const DEFAULT_MODELS: &[(&str, &str)] = &[
    ("SenseNova 6.8 Flash Lite", "sensenova-6.8-flash-lite"),
    ("GPT-6.3 Astra", "gpt-6.3-astra"),
    ("GPT-6.1 Sol", "gpt-6.1-sol"),
    ("GPT-6.1 Terra", "gpt-6.1-terra"),
    ("GPT-5.4 Codex", "gpt-5.4"),
    ("GLM 5.2", "glm-5.2"),
    ("Kimi K3", "kimi-k3"),
    ("DeepSeek V4 Flash", "deepseek-v4-flash"),
    ("DeepSeek V4.1 Flash", "deepseek-v4.1-flash"),
    ("Claude 3.7 Sonnet", "claude-3-7-sonnet-20250219"),
    ("GPT-4o", "gpt-4o"),
];

pub mod agentconfig_links;
pub mod agentconfig_sources;
pub mod codex_import;
pub mod deployment;
pub mod desktop_state;
pub mod file_summary;
pub mod fts_index;
pub mod i18n;
pub mod im_bot_router;
pub mod service;
pub mod session_store;
pub mod task_state;
pub mod triage_inbox;
pub mod turn_runner;
pub mod workspace_trust;
pub mod workspace_watch;
pub use cnx_workspace::{file_browser, github, review};

pub use deployment::{
    default_audit_outbox_path, default_managed_policy_path, global_deployment_store,
    init_host_deployment_policy, install_global_deployment_store, AuditDraft, AuditOutbox,
    AuditOutboxContext, AuditSigner, DeploymentPolicyStore, PolicyEnforcementState,
    PolicyTrustStore, TrustedPolicyKey,
};
pub use i18n::{I18nText, Language};
pub use service::AppService;
pub use turn_runner::{run_turn_with_failover, TurnClientSettings, TurnFailoverOptions};
