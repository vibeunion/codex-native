//! Approval policy dry-run simulator for previewing rule verdicts before execution.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyVerdict {
    Allow,
    AskConfirm,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRule {
    pub id: String,
    pub pattern: String,
    pub verdict: PolicyVerdict,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DryRunResult {
    pub verdict: PolicyVerdict,
    pub matched_rule_id: Option<String>,
    pub reason: String,
}

/// Evaluates a candidate command string against ordered rules without executing it.
pub fn simulate_policy_rules(command: &str, rules: &[ApprovalRule]) -> DryRunResult {
    let norm = command.trim().to_ascii_lowercase();
    for rule in rules {
        let pat = rule.pattern.trim().to_ascii_lowercase();
        if !pat.is_empty() && norm.contains(&pat) {
            return DryRunResult {
                verdict: rule.verdict,
                matched_rule_id: Some(rule.id.clone()),
                reason: rule.reason.clone(),
            };
        }
    }
    DryRunResult {
        verdict: PolicyVerdict::AskConfirm,
        matched_rule_id: None,
        reason: "No explicit rule matched; falls back to confirmation.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_first_rule_and_falls_back_to_confirm() {
        let rules = vec![
            ApprovalRule {
                id: "deny-rm-root".into(),
                pattern: "rm -rf /".into(),
                verdict: PolicyVerdict::Deny,
                reason: "Destructive root delete".into(),
            },
            ApprovalRule {
                id: "allow-cargo-test".into(),
                pattern: "cargo test".into(),
                verdict: PolicyVerdict::Allow,
                reason: "Read/test command".into(),
            },
        ];

        let denied = simulate_policy_rules("sudo rm -rf /tmp", &rules);
        assert_eq!(denied.verdict, PolicyVerdict::Deny);
        assert_eq!(denied.matched_rule_id.as_deref(), Some("deny-rm-root"));

        let allowed = simulate_policy_rules("cargo test --lib", &rules);
        assert_eq!(allowed.verdict, PolicyVerdict::Allow);
        assert_eq!(allowed.matched_rule_id.as_deref(), Some("allow-cargo-test"));

        let fallback = simulate_policy_rules("curl https://example.com", &rules);
        assert_eq!(fallback.verdict, PolicyVerdict::AskConfirm);
        assert!(fallback.matched_rule_id.is_none());
    }
}
