use crate::types::EngineKind;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyProfile {
    CodexStrict,
    PiBalanced,
    PiUnrestricted,
}

#[allow(clippy::derivable_impls)]
impl Default for PolicyProfile {
    fn default() -> Self {
        #[cfg(all(feature = "pi-native", not(feature = "codex-harness")))]
        {
            Self::PiBalanced
        }
        #[cfg(not(all(feature = "pi-native", not(feature = "codex-harness"))))]
        {
            Self::CodexStrict
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeCapabilities {
    pub engine: EngineKind,
    pub streaming: bool,
    pub tools: bool,
    pub approvals: bool,
    pub session_resume: bool,
    pub session_fork: bool,
    pub oauth: bool,
}

impl RuntimeCapabilities {
    pub fn for_engine(engine: EngineKind) -> Self {
        Self {
            engine,
            streaming: true,
            tools: true,
            approvals: matches!(engine, EngineKind::CodexCompatible),
            session_resume: true,
            session_fork: true,
            oauth: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EngineSelection {
    pub default_engine: EngineKind,
    pub default_policy: PolicyProfile,
    pub project_override: Option<EngineKind>,
    pub session_override: Option<EngineKind>,
}

impl EngineSelection {
    pub fn effective_engine(&self) -> EngineKind {
        self.session_override
            .or(self.project_override)
            .unwrap_or(self.default_engine)
    }
}

pub fn check_tool_policy(
    profile: PolicyProfile,
    tool_name: &str,
    arguments: &serde_json::Value,
) -> Result<(), String> {
    if profile == PolicyProfile::PiUnrestricted {
        return Ok(());
    }
    if tool_name != "bash" {
        return Ok(());
    }
    let Some(command) = arguments.get("command").and_then(|v| v.as_str()) else {
        return Ok(());
    };
    let lower = command.to_ascii_lowercase();
    let normalized = lower.split_whitespace().collect::<Vec<_>>().join(" ");

    const CATASTROPHIC_PATTERNS: &[(&str, &str)] = &[
        ("rm -rf /", "root filesystem deletion"),
        ("rm -fr /", "root filesystem deletion"),
        ("rm -rf /*", "root filesystem deletion"),
        ("rm -fr /*", "root filesystem deletion"),
        ("mkfs", "filesystem formatting"),
        ("dd if=", "raw disk image write"),
        (":(){:|:&};:", "fork bomb"),
    ];
    for (pattern, reason) in CATASTROPHIC_PATTERNS {
        if normalized.contains(pattern) {
            return Err(format!(
                "Blocked by execution policy ({profile:?}): command matches catastrophic pattern '{pattern}' ({reason}). Switch to Unrestricted policy or run an explicit safe command."
            ));
        }
    }

    if profile == PolicyProfile::CodexStrict {
        const STRICT_PATTERNS: &[(&str, &str)] = &[
            ("git reset --hard", "destructive git reset"),
            ("git push --force", "force push"),
            ("git push -f", "force push"),
            ("git clean -fd", "destructive untracked file cleanup"),
            ("git clean -xdf", "destructive untracked file cleanup"),
        ];
        for (pattern, reason) in STRICT_PATTERNS {
            if normalized.contains(pattern) {
                return Err(format!(
                    "Blocked by CodexStrict policy: '{pattern}' ({reason}) requires Balanced/Unrestricted policy or manual execution."
                ));
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn policy_allows_normal_commands_and_enforces_destructive_guards() {
        for profile in [
            PolicyProfile::CodexStrict,
            PolicyProfile::PiBalanced,
            PolicyProfile::PiUnrestricted,
        ] {
            for cmd in [
                "cargo test",
                "ls -la",
                "git status",
                "git diff",
                "printf ok",
            ] {
                assert!(check_tool_policy(profile, "bash", &json!({"command": cmd})).is_ok());
            }
        }

        let hard_reset = json!({"command": "git reset --hard HEAD~1"});
        assert!(check_tool_policy(PolicyProfile::CodexStrict, "bash", &hard_reset).is_err());
        assert!(check_tool_policy(PolicyProfile::PiBalanced, "bash", &hard_reset).is_ok());
        assert!(check_tool_policy(PolicyProfile::PiUnrestricted, "bash", &hard_reset).is_ok());

        let catastrophic = json!({"command": "rm -rf /"});
        assert!(check_tool_policy(PolicyProfile::CodexStrict, "bash", &catastrophic).is_err());
        assert!(check_tool_policy(PolicyProfile::PiBalanced, "bash", &catastrophic).is_err());
        assert!(check_tool_policy(PolicyProfile::PiUnrestricted, "bash", &catastrophic).is_ok());
    }
}
