#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod audit_log;
pub mod auto_reviewer;
pub mod codex_rules;
pub mod deployment;
pub mod dlp;
pub mod hook_trust;
pub mod hooks;
pub mod outbound;
pub mod output_spool;
pub mod receipts;
pub mod runtime;

pub use audit_log::{default_audit_log_path, export_audit_csv, read_audit_entries, AuditLogEntry};
pub use auto_reviewer::{
    evaluate_auto_approval_review, ApprovalsReviewerMode, AutoReviewVerdict,
    AUTO_REVIEW_RECEIPT_BADGE,
};
pub use codex_rules::{
    codex_rules_to_approval_rules, import_codex_approval_rules, load_codex_approval_rules,
    load_default_codex_approval_rules, merge_codex_approval_rules, parse_codex_rules_str,
    CodexPrefixRule, CodexRuleDecision,
};
pub use deployment::{
    audit_entry_hash, default_audit_outbox_path, default_managed_policy_path,
    default_policy_cache_path, evaluate_policy_state, fail_closed_for_failure,
    global_deployment_store, install_global_deployment_store, load_verified_policy_file,
    map_control_plane_error, policy_now_ms, policy_signing_bytes, sha256_hex_bytes,
    verify_audit_chain, verify_signed_policy, AuditDraft, AuditOutbox, AuditOutboxContext,
    AuditSigner, DeploymentPolicyStore, PolicyEnforcementState, PolicyFileAdapter,
    PolicyTrustStore, TrustedPolicyKey, AUDIT_GENESIS_HASH, DEFAULT_AUDIT_OUTBOX_CAPACITY,
};
pub use dlp::{DlpConfig, DlpRedactionReport};
pub use hook_trust::{
    apply_hook_updated_input, sha256_hex, spill_large_hook_context, HookExecutionPolicy,
    HookSourceKind, HookTrustStatus, DEFAULT_HOOK_ADDITIONAL_CONTEXT_TOKEN_LIMIT,
    MAX_CONCURRENT_ASYNC_HOOKS,
};
pub use hooks::{
    compute_hook_trust_sha256, drain_completed_async_hook_outcomes, evaluate_hook_trust,
    hook_trust_key, load_system_managed_hooks, run_hooks_with_mcp, run_hooks_with_policy,
    HookConfig, HookEvent, HookKind, HookRunOutcome,
};
pub use outbound::{
    detect_outbound_submission_command, extract_outbound_submission_preview,
    OutboundSubmissionKind, OutboundSubmissionPreview,
};
pub use output_spool::{
    spool_large_tool_output, spool_large_tool_output_in, SpooledOutput,
    DEFAULT_TOOL_OUTPUT_INLINE_LIMIT,
};
pub use receipts::{
    default_approval_receipt_path, global_approval_receipt_store, ApprovalReceipt,
    ApprovalReceiptDraft, ApprovalReceiptStore, DEFAULT_MAX_APPROVAL_TTL_SECS,
};
pub use runtime::{
    assess_tool_approval_risk, evaluate_tool_policy, evaluate_tool_policy_with_rules,
    ApprovalRiskAssessment, ApprovalRiskLevel, ApprovalRule, ApprovalRuleAction, ApprovalRuleScope,
    ApprovalRuleSource, PolicyProfile, RuntimeCapabilities, ToolPolicyVerdict,
};
