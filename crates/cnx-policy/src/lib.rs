#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod audit_log;
pub mod codex_rules;
pub mod dlp;
pub mod hooks;
pub mod output_spool;
pub mod runtime;

pub use audit_log::{default_audit_log_path, export_audit_csv, read_audit_entries, AuditLogEntry};
pub use codex_rules::{
    codex_rules_to_approval_rules, import_codex_approval_rules, load_codex_approval_rules,
    load_default_codex_approval_rules, merge_codex_approval_rules, parse_codex_rules_str,
    CodexPrefixRule, CodexRuleDecision,
};
pub use dlp::{DlpConfig, DlpRedactionReport};
pub use hooks::{run_hooks_with_mcp, HookConfig, HookEvent, HookKind, HookRunOutcome};
pub use output_spool::{
    spool_large_tool_output, spool_large_tool_output_in, SpooledOutput,
    DEFAULT_TOOL_OUTPUT_INLINE_LIMIT,
};
pub use runtime::{
    assess_tool_approval_risk, evaluate_tool_policy, evaluate_tool_policy_with_rules,
    ApprovalRiskAssessment, ApprovalRiskLevel, ApprovalRule, ApprovalRuleAction, ApprovalRuleScope,
    ApprovalRuleSource, PolicyProfile, RuntimeCapabilities, ToolPolicyVerdict,
};
