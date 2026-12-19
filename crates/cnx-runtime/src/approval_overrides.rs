//! Per-thread approval overrides, unsandboxed retry confirmation gates, and hook failure policies.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadApprovalOverride {
    #[default]
    InheritGlobal,
    StrictPrompt,
    WorkspaceWriteAuto,
    ReadOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectiveApprovalPolicy {
    StrictPrompt,
    WorkspaceWriteAuto,
    ReadOnly,
}

pub fn resolve_effective_approval(
    global_policy: EffectiveApprovalPolicy,
    thread_override: ThreadApprovalOverride,
) -> EffectiveApprovalPolicy {
    match thread_override {
        ThreadApprovalOverride::InheritGlobal => global_policy,
        ThreadApprovalOverride::StrictPrompt => EffectiveApprovalPolicy::StrictPrompt,
        ThreadApprovalOverride::WorkspaceWriteAuto => EffectiveApprovalPolicy::WorkspaceWriteAuto,
        ThreadApprovalOverride::ReadOnly => EffectiveApprovalPolicy::ReadOnly,
    }
}

/// Requires an explicit fresh confirmation whenever a failed sandboxed command asks to retry unsandboxed.
pub const fn requires_fresh_unsandboxed_confirmation(
    failed_in_sandbox: bool,
    requests_unsandboxed_retry: bool,
) -> bool {
    failed_in_sandbox && requests_unsandboxed_retry
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookFailurePolicy {
    #[default]
    AllowContinue,
    BlockToolCall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookGateDecision {
    Proceed,
    Block,
}

/// Evaluates a synchronous PreToolUse hook exit code against its configured failure policy.
pub const fn evaluate_pre_tool_hook_outcome(
    exit_code: i32,
    on_failure: HookFailurePolicy,
) -> HookGateDecision {
    if exit_code == 0 {
        HookGateDecision::Proceed
    } else {
        match on_failure {
            HookFailurePolicy::AllowContinue => HookGateDecision::Proceed,
            HookFailurePolicy::BlockToolCall => HookGateDecision::Block,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_override_wins_over_global_policy() {
        assert_eq!(
            resolve_effective_approval(
                EffectiveApprovalPolicy::WorkspaceWriteAuto,
                ThreadApprovalOverride::InheritGlobal
            ),
            EffectiveApprovalPolicy::WorkspaceWriteAuto
        );
        assert_eq!(
            resolve_effective_approval(
                EffectiveApprovalPolicy::WorkspaceWriteAuto,
                ThreadApprovalOverride::StrictPrompt
            ),
            EffectiveApprovalPolicy::StrictPrompt
        );
    }

    #[test]
    fn unsandboxed_retry_and_block_hook_enforce_hard_gates() {
        assert!(requires_fresh_unsandboxed_confirmation(true, true));
        assert!(!requires_fresh_unsandboxed_confirmation(false, true));
        assert_eq!(
            evaluate_pre_tool_hook_outcome(0, HookFailurePolicy::BlockToolCall),
            HookGateDecision::Proceed
        );
        assert_eq!(
            evaluate_pre_tool_hook_outcome(1, HookFailurePolicy::BlockToolCall),
            HookGateDecision::Block
        );
        assert_eq!(
            evaluate_pre_tool_hook_outcome(1, HookFailurePolicy::AllowContinue),
            HookGateDecision::Proceed
        );
    }
}
