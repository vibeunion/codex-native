use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceTrustReport {
    pub workspace_key: String,
    pub has_worktree_setup: bool,
    pub has_project_hooks: bool,
    pub has_project_mcp: bool,
    pub has_project_codex_config: bool,
    pub risk_items: Vec<String>,
}

impl WorkspaceTrustReport {
    pub fn has_risks(&self) -> bool {
        !self.risk_items.is_empty()
    }
}

pub fn canonical_workspace_key(root: &Path) -> String {
    std::fs::canonicalize(root)
        .unwrap_or_else(|_| root.to_path_buf())
        .display()
        .to_string()
}

pub fn inspect_workspace_risks(root: &Path) -> WorkspaceTrustReport {
    let mut report = WorkspaceTrustReport {
        workspace_key: canonical_workspace_key(root),
        ..Default::default()
    };

    for rel in [
        ".codex/worktree-setup.sh",
        ".codex/setup.sh",
        ".pi/worktree-setup.sh",
    ] {
        if root.join(rel).is_file() {
            report.has_worktree_setup = true;
            report.risk_items.push(rel.to_string());
        }
    }

    for rel in [".codex/hooks.json", ".pi/hooks.json"] {
        if root.join(rel).is_file() {
            report.has_project_hooks = true;
            report.risk_items.push(rel.to_string());
        }
    }

    for rel in [".mcp.json", ".cursor/mcp.json"] {
        if root.join(rel).is_file() {
            report.has_project_mcp = true;
            report.risk_items.push(rel.to_string());
        }
    }

    if root.join(".codex/config.toml").is_file() {
        report.has_project_codex_config = true;
        report.risk_items.push(".codex/config.toml".to_string());
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_directory_reports_no_risks() {
        let dir = tempfile::tempdir().unwrap();
        let report = inspect_workspace_risks(dir.path());
        assert!(!report.has_risks());
        assert!(report.risk_items.is_empty());
    }

    #[test]
    fn workspace_with_hooks_and_mcp_reports_expected_risks() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
        std::fs::write(dir.path().join(".codex/hooks.json"), "{}").unwrap();
        std::fs::write(dir.path().join(".mcp.json"), "{}").unwrap();

        let report = inspect_workspace_risks(dir.path());
        assert!(report.has_risks());
        assert!(report.has_project_hooks);
        assert!(report.has_project_mcp);
        assert!(!report.has_worktree_setup);
        assert!(report.risk_items.contains(&".codex/hooks.json".to_string()));
        assert!(report.risk_items.contains(&".mcp.json".to_string()));
    }
}
