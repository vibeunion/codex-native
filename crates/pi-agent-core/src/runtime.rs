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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolPolicyVerdict {
    Allow,
    RequireApproval {
        reason: String,
        approval_key: String,
    },
    Deny {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolApprovalDecision {
    AllowOnce,
    AllowForSession,
    Deny { reason: Option<String> },
}

pub fn is_desktop_write_action(arguments: &serde_json::Value) -> bool {
    let action = arguments
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    matches!(
        action,
        "click" | "type_text" | "hotkey" | "focus_app" | "launch_app"
    )
}

pub fn evaluate_tool_policy(
    profile: PolicyProfile,
    tool_name: &str,
    arguments: &serde_json::Value,
) -> ToolPolicyVerdict {
    evaluate_tool_policy_with_options(profile, tool_name, arguments, true)
}

pub fn evaluate_tool_policy_with_options(
    profile: PolicyProfile,
    tool_name: &str,
    arguments: &serde_json::Value,
    desktop_control_enabled: bool,
) -> ToolPolicyVerdict {
    if tool_name == "desktop" {
        if is_desktop_write_action(arguments) {
            if !desktop_control_enabled {
                return ToolPolicyVerdict::Deny {
                    reason: "桌面控制写操作已关闭。请在「设置 → 常规 → 系统权限与自动化」中开启「允许桌面控制」。 / Desktop control writes are disabled. Enable 'Allow desktop control' in Settings → General.".into(),
                };
            }
            if let Err(reason) = check_desktop_policy(profile, arguments) {
                return ToolPolicyVerdict::Deny { reason };
            }
            if matches!(
                profile,
                PolicyProfile::CodexStrict | PolicyProfile::PiBalanced
            ) {
                let action = arguments
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("control");
                return ToolPolicyVerdict::RequireApproval {
                    reason: format!(
                        "执行桌面控制操作 ({action}) / Execute desktop control ({action})"
                    ),
                    approval_key: format!("desktop:{action}"),
                };
            }
        }
        return ToolPolicyVerdict::Allow;
    }

    if profile == PolicyProfile::PiUnrestricted {
        return ToolPolicyVerdict::Allow;
    }

    if tool_name == "bash" {
        if let Some(command) = arguments.get("command").and_then(|v| v.as_str()) {
            let normalized = command
                .to_ascii_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");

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
                    return ToolPolicyVerdict::Deny {
                        reason: format!(
                            "Blocked by execution policy ({profile:?}): command matches catastrophic pattern '{pattern}' ({reason})."
                        ),
                    };
                }
            }

            if profile == PolicyProfile::PiBalanced {
                const BALANCED_APPROVAL_PATTERNS: &[(&str, &str)] = &[
                    ("git reset --hard", "git reset --hard"),
                    ("git push --force", "git push --force"),
                    ("git push -f", "git push -f"),
                    ("git clean -fd", "git clean -fd"),
                    ("git clean -xdf", "git clean -xdf"),
                    ("rm -rf", "rm -rf"),
                    ("rm -fr", "rm -fr"),
                    ("sudo ", "sudo"),
                    ("chmod ", "chmod"),
                    ("chown ", "chown"),
                    ("| sh", "pipe to sh"),
                    ("| bash", "pipe to bash"),
                ];
                for (pattern, label) in BALANCED_APPROVAL_PATTERNS {
                    if normalized.contains(pattern) {
                        return ToolPolicyVerdict::RequireApproval {
                            reason: format!("高风险命令 ({label}) / High-risk command ({label})"),
                            approval_key: format!("bash:{pattern}"),
                        };
                    }
                }
                return ToolPolicyVerdict::Allow;
            }

            if profile == PolicyProfile::CodexStrict {
                if is_safe_readonly_bash(&normalized) {
                    return ToolPolicyVerdict::Allow;
                }
                let cmd_head = normalized
                    .split_whitespace()
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("command");
                return ToolPolicyVerdict::RequireApproval {
                    reason: "执行终端命令 / Execute shell command".into(),
                    approval_key: format!("bash:{cmd_head}"),
                };
            }
        }
    }

    if profile == PolicyProfile::CodexStrict {
        match tool_name {
            "read_file" | "grep" | "find_files" | "todo" | "calc" | "delegate_subagent" => {
                return ToolPolicyVerdict::Allow;
            }
            "write_file" | "edit_file" => {
                return ToolPolicyVerdict::RequireApproval {
                    reason: "修改工作区文件 / Modify workspace file".into(),
                    approval_key: format!("tool:{tool_name}"),
                };
            }
            "office" => {
                let action = arguments
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                if matches!(
                    action,
                    "csv_query" | "table_stats" | "docx_read" | "docx_stats" | "chart_bar"
                ) {
                    return ToolPolicyVerdict::Allow;
                }
                return ToolPolicyVerdict::RequireApproval {
                    reason: "执行办公文件写入操作 / Run office write action".into(),
                    approval_key: format!("office:{action}"),
                };
            }
            "browser" => {
                if let Err(reason) = check_browser_policy(profile, arguments) {
                    return ToolPolicyVerdict::Deny { reason };
                }
                let action = arguments
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                if matches!(action, "snapshot" | "screenshot") {
                    return ToolPolicyVerdict::Allow;
                }
                return ToolPolicyVerdict::RequireApproval {
                    reason: format!(
                        "执行浏览器操作 ({action}) / Execute browser action ({action})"
                    ),
                    approval_key: format!("browser:{action}"),
                };
            }
            other if other.starts_with("mcp__") => {
                return ToolPolicyVerdict::RequireApproval {
                    reason: format!("执行扩展 MCP 工具 `{other}` / Execute MCP tool `{other}`"),
                    approval_key: format!("tool:{other}"),
                };
            }
            other => {
                return ToolPolicyVerdict::RequireApproval {
                    reason: format!("执行工具 `{other}` / Execute tool `{other}`"),
                    approval_key: format!("tool:{other}"),
                };
            }
        }
    }

    ToolPolicyVerdict::Allow
}

fn is_safe_readonly_bash(normalized: &str) -> bool {
    if normalized.is_empty()
        || normalized.contains(';')
        || normalized.contains("&&")
        || normalized.contains("||")
        || normalized.contains('|')
        || normalized.contains('>')
        || normalized.contains("$(")
        || normalized.contains('`')
    {
        return false;
    }

    const SAFE_PREFIXES: &[&str] = &[
        "ls",
        "pwd",
        "git status",
        "git diff",
        "git log",
        "cat",
        "head",
        "tail",
        "wc",
        "which",
        "echo",
        "printf",
        "rg",
        "find",
        "cargo check",
        "cargo test",
    ];

    SAFE_PREFIXES.iter().any(|prefix| {
        normalized == *prefix
            || normalized
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with(' '))
    })
}

pub fn check_tool_policy(
    profile: PolicyProfile,
    tool_name: &str,
    arguments: &serde_json::Value,
) -> Result<(), String> {
    if profile == PolicyProfile::PiUnrestricted {
        return Ok(());
    }
    if tool_name == "browser" {
        return check_browser_policy(profile, arguments);
    }
    if tool_name == "desktop" {
        return check_desktop_policy(profile, arguments);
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

fn check_browser_policy(
    profile: PolicyProfile,
    arguments: &serde_json::Value,
) -> Result<(), String> {
    if profile != PolicyProfile::CodexStrict {
        return Ok(());
    }
    let action = arguments
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if matches!(action, "open" | "navigate") {
        if let Some(url) = arguments.get("url").and_then(|v| v.as_str()) {
            let trimmed = url.trim().to_ascii_lowercase();
            if trimmed.starts_with("file://") {
                return Err(
                    "Blocked by CodexStrict policy: 'file://' URLs are disabled in browser navigation. Switch to Balanced/Unrestricted policy or use http(s)://.".to_string(),
                );
            }
        }
    }
    Ok(())
}

fn check_desktop_policy(
    profile: PolicyProfile,
    arguments: &serde_json::Value,
) -> Result<(), String> {
    if profile != PolicyProfile::CodexStrict {
        return Ok(());
    }
    let action = arguments
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if action == "hotkey" {
        let normalized = normalize_hotkey_for_policy(arguments);
        const DANGEROUS_HOTKEYS: &[(&str, &str)] = &[
            ("alt+f4", "close window / shutdown prompt"),
            ("cmd+q", "quit active macOS application"),
            ("command+q", "quit active macOS application"),
            ("ctrl+alt+del", "system security screen"),
            ("ctrl+alt+delete", "system security screen"),
            ("cmd+option+esc", "macOS force quit dialog"),
            ("cmd+alt+esc", "macOS force quit dialog"),
        ];
        for (pattern, reason) in DANGEROUS_HOTKEYS {
            if normalized == *pattern {
                return Err(format!(
                    "Blocked by CodexStrict policy: desktop hotkey '{pattern}' ({reason}) requires Balanced/Unrestricted policy or manual execution."
                ));
            }
        }
    }
    Ok(())
}

fn normalize_hotkey_for_policy(arguments: &serde_json::Value) -> String {
    if let Some(keys) = arguments.get("keys").and_then(|v| v.as_array()) {
        return keys
            .iter()
            .filter_map(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("+");
    }
    arguments
        .get("hotkey")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("+")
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

    #[test]
    fn policy_guards_browser_and_desktop_strict_actions() {
        let file_nav = json!({"action": "navigate", "url": "file:///etc/passwd"});
        assert!(check_tool_policy(PolicyProfile::CodexStrict, "browser", &file_nav).is_err());
        assert!(check_tool_policy(PolicyProfile::PiBalanced, "browser", &file_nav).is_ok());

        let quit_key = json!({"action": "hotkey", "keys": ["Cmd", "Q"]});
        assert!(check_tool_policy(PolicyProfile::CodexStrict, "desktop", &quit_key).is_err());
        assert!(check_tool_policy(PolicyProfile::PiBalanced, "desktop", &quit_key).is_ok());

        let safe_key = json!({"action": "hotkey", "keys": ["Cmd", "C"]});
        assert!(check_tool_policy(PolicyProfile::CodexStrict, "desktop", &safe_key).is_ok());
    }

    #[test]
    fn evaluate_tool_policy_distinguishes_strict_balanced_and_unrestricted() {
        assert_eq!(
            evaluate_tool_policy(PolicyProfile::CodexStrict, "read_file", &json!({})),
            ToolPolicyVerdict::Allow
        );
        assert_eq!(
            evaluate_tool_policy(
                PolicyProfile::CodexStrict,
                "bash",
                &json!({"command": "git status --short"})
            ),
            ToolPolicyVerdict::Allow
        );
        assert_eq!(
            evaluate_tool_policy(
                PolicyProfile::CodexStrict,
                "office",
                &json!({"action": "csv_query"})
            ),
            ToolPolicyVerdict::Allow
        );

        assert!(matches!(
            evaluate_tool_policy(
                PolicyProfile::CodexStrict,
                "bash",
                &json!({"command": "ls && rm foo"})
            ),
            ToolPolicyVerdict::RequireApproval { .. }
        ));
        assert!(matches!(
            evaluate_tool_policy(PolicyProfile::CodexStrict, "write_file", &json!({})),
            ToolPolicyVerdict::RequireApproval { approval_key, .. } if approval_key == "tool:write_file"
        ));
        assert!(matches!(
            evaluate_tool_policy(
                PolicyProfile::CodexStrict,
                "office",
                &json!({"action": "slides_gen"})
            ),
            ToolPolicyVerdict::RequireApproval { approval_key, .. } if approval_key == "office:slides_gen"
        ));

        assert_eq!(
            evaluate_tool_policy(PolicyProfile::PiBalanced, "write_file", &json!({})),
            ToolPolicyVerdict::Allow
        );
        assert!(matches!(
            evaluate_tool_policy(
                PolicyProfile::PiBalanced,
                "bash",
                &json!({"command": "git reset --hard HEAD~1"})
            ),
            ToolPolicyVerdict::RequireApproval { .. }
        ));

        assert!(matches!(
            evaluate_tool_policy(
                PolicyProfile::PiBalanced,
                "bash",
                &json!({"command": "rm -rf /"})
            ),
            ToolPolicyVerdict::Deny { .. }
        ));
        assert_eq!(
            evaluate_tool_policy(
                PolicyProfile::PiUnrestricted,
                "bash",
                &json!({"command": "rm -rf /"})
            ),
            ToolPolicyVerdict::Allow
        );
    }

    #[test]
    fn desktop_master_switch_and_write_approval_enforced_across_profiles() {
        let click = json!({"action": "click", "x": 100, "y": 200});
        let screenshot = json!({"action": "screenshot"});

        for profile in [
            PolicyProfile::CodexStrict,
            PolicyProfile::PiBalanced,
            PolicyProfile::PiUnrestricted,
        ] {
            assert!(matches!(
                evaluate_tool_policy_with_options(profile, "desktop", &click, false),
                ToolPolicyVerdict::Deny { .. }
            ));
            assert_eq!(
                evaluate_tool_policy_with_options(profile, "desktop", &screenshot, false),
                ToolPolicyVerdict::Allow
            );
        }

        assert!(matches!(
            evaluate_tool_policy_with_options(PolicyProfile::CodexStrict, "desktop", &click, true),
            ToolPolicyVerdict::RequireApproval { approval_key, .. } if approval_key == "desktop:click"
        ));
        assert!(matches!(
            evaluate_tool_policy_with_options(PolicyProfile::PiBalanced, "desktop", &click, true),
            ToolPolicyVerdict::RequireApproval { approval_key, .. } if approval_key == "desktop:click"
        ));
        assert_eq!(
            evaluate_tool_policy_with_options(
                PolicyProfile::PiUnrestricted,
                "desktop",
                &click,
                true
            ),
            ToolPolicyVerdict::Allow
        );
    }
}
