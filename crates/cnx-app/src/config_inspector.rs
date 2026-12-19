//! Layered configuration precedence inspector (`/debug-config`) and live workspace
//! hot-reload coordinator (`/reload`).

use crate::desktop_state::Preferences;
use cnx_protocol::session::Session;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigLayerOrigin {
    ManagedDeploymentPolicy,
    SessionThreadOverride,
    WorkspaceConfig,
    UserGlobalPreferences,
}

impl ConfigLayerOrigin {
    pub fn label_en(self) -> &'static str {
        match self {
            Self::ManagedDeploymentPolicy => "1. Managed Deployment Policy",
            Self::SessionThreadOverride => "2. Session Thread Override",
            Self::WorkspaceConfig => "3. Workspace (.codex / AGENTS.md)",
            Self::UserGlobalPreferences => "4. User Global Preferences",
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::ManagedDeploymentPolicy => "1. 托管部署安全策略",
            Self::SessionThreadOverride => "2. 当前会话临时覆盖",
            Self::WorkspaceConfig => "3. 工作区配置 (.codex / AGENTS.md)",
            Self::UserGlobalPreferences => "4. 用户全局偏好设置",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigEffectiveEntry {
    pub key: String,
    pub effective_value: String,
    pub winning_layer: ConfigLayerOrigin,
    pub overridden_layers: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigLayerReport {
    pub workspace_root: String,
    pub instruction_chain: Vec<String>,
    pub entries: Vec<ConfigEffectiveEntry>,
}

impl ConfigLayerReport {
    pub fn format_markdown(&self, chinese: bool) -> String {
        let mut out = String::new();
        if chinese {
            out.push_str("### 配置层优先级诊断 (`/debug-config`)\n\n");
            out.push_str(&format!("- **当前工作区**: `{}`\n", self.workspace_root));
            if self.instruction_chain.is_empty() {
                out.push_str("- **生效规则链**: （未发现层级规则文件）\n\n");
            } else {
                out.push_str(&format!(
                    "- **生效规则链（按合并顺序）**: {}\n\n",
                    self.instruction_chain
                        .iter()
                        .map(|s| format!("`{s}`"))
                        .collect::<Vec<_>>()
                        .join(" -> ")
                ));
            }
            out.push_str(
                "| 配置项 | 当前生效值 | 胜出层级 | 被覆盖层级 |\n| :--- | :--- | :--- | :--- |\n",
            );
            for item in &self.entries {
                let over = if item.overridden_layers.is_empty() {
                    "—".to_string()
                } else {
                    item.overridden_layers.join(", ")
                };
                out.push_str(&format!(
                    "| `{}` | `{}` | {} | {} |\n",
                    item.key,
                    item.effective_value,
                    item.winning_layer.label_zh(),
                    over
                ));
            }
        } else {
            out.push_str("### Configuration Layer Precedence (`/debug-config`)\n\n");
            out.push_str(&format!(
                "- **Workspace Root**: `{}`\n",
                self.workspace_root
            ));
            if self.instruction_chain.is_empty() {
                out.push_str("- **Instruction Chain**: (none discovered)\n\n");
            } else {
                out.push_str(&format!(
                    "- **Instruction Chain (merge order)**: {}\n\n",
                    self.instruction_chain
                        .iter()
                        .map(|s| format!("`{s}`"))
                        .collect::<Vec<_>>()
                        .join(" -> ")
                ));
            }
            out.push_str("| Key | Effective Value | Winning Layer | Overridden Layers |\n| :--- | :--- | :--- | :--- |\n");
            for item in &self.entries {
                let over = if item.overridden_layers.is_empty() {
                    "—".to_string()
                } else {
                    item.overridden_layers.join(", ")
                };
                out.push_str(&format!(
                    "| `{}` | `{}` | {} | {} |\n",
                    item.key,
                    item.effective_value,
                    item.winning_layer.label_en(),
                    over
                ));
            }
        }
        out
    }
}

/// Inspects effective configuration values across Managed Policy -> Thread Override ->
/// Workspace `.codex` / `AGENTS.md` -> User Global Preferences.
pub fn inspect_effective_config_layers(
    workspace: &Path,
    session: &Session,
    prefs: &Preferences,
    managed_policy_active: bool,
    managed_disallow_full_access: bool,
) -> ConfigLayerReport {
    let instructions = cnx_runtime::workspace_context::discover_instructions_for_paths(
        workspace,
        None,
        session
            .package_scope
            .as_deref()
            .map(|s| vec![workspace.join(s)])
            .unwrap_or_default()
            .as_slice(),
    );
    let instruction_chain: Vec<String> = instructions.into_iter().map(|i| i.label).collect();

    let mut entries = Vec::new();

    // 1. Model resolution
    let (eff_model, model_layer, model_over) = if let Some(m) = session
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        (
            m.to_string(),
            ConfigLayerOrigin::SessionThreadOverride,
            vec![format!("global={}", prefs.model)],
        )
    } else {
        (
            prefs.model.clone(),
            ConfigLayerOrigin::UserGlobalPreferences,
            Vec::new(),
        )
    };
    entries.push(ConfigEffectiveEntry {
        key: "model".into(),
        effective_value: eff_model,
        winning_layer: model_layer,
        overridden_layers: model_over,
    });

    // 2. Sandbox mode resolution
    let global_sb = format!("{:?}", prefs.sandbox_mode).to_ascii_lowercase();
    let (eff_sb, sb_layer, sb_over) = if managed_policy_active && managed_disallow_full_access {
        (
            "workspace_write (clamped)".into(),
            ConfigLayerOrigin::ManagedDeploymentPolicy,
            vec![format!("global={global_sb}")],
        )
    } else if let Some(sb) = session.sandbox_mode_override.as_deref() {
        (
            sb.to_string(),
            ConfigLayerOrigin::SessionThreadOverride,
            vec![format!("global={global_sb}")],
        )
    } else {
        (
            global_sb,
            ConfigLayerOrigin::UserGlobalPreferences,
            Vec::new(),
        )
    };
    entries.push(ConfigEffectiveEntry {
        key: "sandbox_mode".into(),
        effective_value: eff_sb,
        winning_layer: sb_layer,
        overridden_layers: sb_over,
    });

    // 3. Approvals reviewer
    let global_rev = format!("{:?}", prefs.approvals_reviewer).to_ascii_lowercase();
    let (eff_rev, rev_layer, rev_over) =
        if let Some(ov) = session.approvals_reviewer_override.as_deref() {
            (
                ov.to_string(),
                ConfigLayerOrigin::SessionThreadOverride,
                vec![format!("global={global_rev}")],
            )
        } else {
            (
                global_rev,
                ConfigLayerOrigin::UserGlobalPreferences,
                Vec::new(),
            )
        };
    entries.push(ConfigEffectiveEntry {
        key: "approvals_reviewer".into(),
        effective_value: eff_rev,
        winning_layer: rev_layer,
        overridden_layers: rev_over,
    });

    // 4. Workbench mode & reply language
    entries.push(ConfigEffectiveEntry {
        key: "workbench_mode".into(),
        effective_value: format!("{:?}", prefs.workbench_mode).to_ascii_lowercase(),
        winning_layer: ConfigLayerOrigin::UserGlobalPreferences,
        overridden_layers: Vec::new(),
    });
    entries.push(ConfigEffectiveEntry {
        key: "reply_language".into(),
        effective_value: format!("{:?}", prefs.reply_language).to_ascii_lowercase(),
        winning_layer: ConfigLayerOrigin::UserGlobalPreferences,
        overridden_layers: Vec::new(),
    });

    // 5. Monorepo package scope
    if let Some(scope) = session.package_scope.as_deref() {
        entries.push(ConfigEffectiveEntry {
            key: "package_scope".into(),
            effective_value: scope.to_string(),
            winning_layer: ConfigLayerOrigin::WorkspaceConfig,
            overridden_layers: Vec::new(),
        });
    }

    ConfigLayerReport {
        workspace_root: workspace.display().to_string(),
        instruction_chain,
        entries,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceReloadSummary {
    pub instructions_loaded: usize,
    pub skills_loaded: usize,
    pub memories_loaded: usize,
    pub mcp_servers_configured: usize,
}

impl WorkspaceReloadSummary {
    pub fn format_notice(&self, chinese: bool) -> String {
        if chinese {
            format!(
                "已无损热重载当前会话上下文：{} 份规则文件 · {} 项技能 · {} 条记忆 · {} 个 MCP 服务",
                self.instructions_loaded,
                self.skills_loaded,
                self.memories_loaded,
                self.mcp_servers_configured
            )
        } else {
            format!(
                "Hot-reloaded in active thread: {} rule file(s) · {} skill(s) · {} memory item(s) · {} MCP server(s)",
                self.instructions_loaded,
                self.skills_loaded,
                self.memories_loaded,
                self.mcp_servers_configured
            )
        }
    }
}

/// Re-scans disk-backed workspace instruction files, skills, and local memories for `/reload`.
pub fn reload_workspace_context_snapshot(
    workspace: &Path,
    memory_store_path: &Path,
    mcp_servers_configured: usize,
) -> WorkspaceReloadSummary {
    let instructions =
        cnx_runtime::workspace_context::discover_instructions_for_paths(workspace, None, &[]);
    let skills = cnx_runtime::skills::SkillRegistry::with_workspace_skills(workspace);
    let memories = cnx_runtime::local_memory::load_memories(memory_store_path);
    WorkspaceReloadSummary {
        instructions_loaded: instructions.len(),
        skills_loaded: skills.all().len(),
        memories_loaded: memories.len(),
        mcp_servers_configured,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspects_precedence_layers_and_formats_reload_summary() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "# Root rules\n").unwrap();
        std::fs::write(dir.path().join("AGENTS.override.md"), "# Local override\n").unwrap();

        let mut session = Session::new("s-cfg", "Debug Config");
        session.model = Some("gpt-6.3-astra".into());
        session.sandbox_mode_override = Some("read_only".into());
        session.approvals_reviewer_override = Some("auto_review".into());

        let prefs = Preferences::default();
        let report = inspect_effective_config_layers(dir.path(), &session, &prefs, false, false);
        assert!(!report.instruction_chain.is_empty());
        let model_entry = report.entries.iter().find(|e| e.key == "model").unwrap();
        assert_eq!(
            model_entry.winning_layer,
            ConfigLayerOrigin::SessionThreadOverride
        );
        assert_eq!(model_entry.effective_value, "gpt-6.3-astra");

        let clamped = inspect_effective_config_layers(dir.path(), &session, &prefs, true, true);
        let sb_entry = clamped
            .entries
            .iter()
            .find(|e| e.key == "sandbox_mode")
            .unwrap();
        assert_eq!(
            sb_entry.winning_layer,
            ConfigLayerOrigin::ManagedDeploymentPolicy
        );

        let mem_file = dir.path().join("memories.json");
        let summary = reload_workspace_context_snapshot(dir.path(), &mem_file, 3);
        assert!(summary.instructions_loaded >= 1);
        assert_eq!(summary.mcp_servers_configured, 3);
        assert!(summary.format_notice(false).contains("Hot-reloaded"));
    }
}
