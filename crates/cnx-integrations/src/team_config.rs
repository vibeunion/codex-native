//! Team shared workspace configuration stored at `.codex-native/team.toml`.

use anyhow::{Context, Result};
use cnx_mcp::McpServerConfig;
use cnx_sandbox::sandbox::SandboxMode;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TeamWorkspaceConfig {
    pub recommended_model: String,
    pub sandbox_mode: Option<SandboxMode>,
    pub worktree_setup_script: String,
    pub approval_allow_prefixes: Vec<String>,
    pub mcp_servers: Vec<McpServerConfig>,
    pub skill_repos: Vec<String>,
}

pub fn team_config_path(workspace: &Path) -> PathBuf {
    workspace.join(".codex-native").join("team.toml")
}

/// Strips inline env secret values and bearer headers before exporting into Git.
pub fn sanitize_team_config(cfg: &TeamWorkspaceConfig) -> TeamWorkspaceConfig {
    let mut clean = cfg.clone();
    for srv in &mut clean.mcp_servers {
        srv.headers.clear();
        for v in srv.env.values_mut() {
            if !v.starts_with('$') {
                *v = "${SECRET}".into();
            }
        }
    }
    clean
}

pub fn load_team_config(workspace: &Path) -> Option<TeamWorkspaceConfig> {
    let path = team_config_path(workspace);
    let raw = cnx_protocol::paths::read_contained_utf8(workspace, &path, 256 * 1024)?;
    toml::from_str::<TeamWorkspaceConfig>(&raw).ok()
}

pub fn save_team_config(workspace: &Path, cfg: &TeamWorkspaceConfig) -> Result<PathBuf> {
    use std::io::Write as _;
    let clean = sanitize_team_config(cfg);
    let canon_ws = fs::canonicalize(workspace)
        .with_context(|| format!("Workspace unavailable: {}", workspace.display()))?;
    let path = team_config_path(workspace);
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Invalid team config path"))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create dir {}", parent.display()))?;
    anyhow::ensure!(
        !fs::symlink_metadata(parent)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
            && fs::canonicalize(parent)?.starts_with(&canon_ws),
        "Team config directory escapes workspace"
    );
    if let Ok(meta) = fs::symlink_metadata(&path) {
        anyhow::ensure!(
            !meta.file_type().is_symlink(),
            "Refusing to overwrite symlink {}",
            path.display()
        );
    }
    let body = toml::to_string_pretty(&clean).context("Failed to serialize team.toml")?;
    let nonce: u64 = rand::random();
    let stage = parent.join(format!(".tmp-team-{}-{nonce:016x}", std::process::id()));
    let write_res = (|| -> Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&stage)?;
        f.write_all(body.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&stage);
        return Err(err);
    }
    fs::rename(&stage, &path).with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn team_config_roundtrips_and_sanitizes_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let mut srv = McpServerConfig {
            id: "linear".into(),
            name: "Linear".into(),
            command: "npx".into(),
            args: vec!["linear-mcp".into()],
            ..Default::default()
        };
        srv.env
            .insert("LINEAR_API_KEY".into(), "lin_api_real_secret".into());
        srv.headers
            .insert("Authorization".into(), "Bearer secret".into());

        let cfg = TeamWorkspaceConfig {
            recommended_model: "gpt-5.4".into(),
            sandbox_mode: Some(SandboxMode::WorkspaceWrite),
            worktree_setup_script: "npm ci".into(),
            approval_allow_prefixes: vec!["cargo test".into()],
            mcp_servers: vec![srv],
            skill_repos: vec!["anthropics/skills".into()],
        };
        let path = save_team_config(tmp.path(), &cfg).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("lin_api_real_secret"));
        assert!(!raw.contains("Bearer secret"));

        let loaded = load_team_config(tmp.path()).unwrap();
        assert_eq!(loaded.recommended_model, "gpt-5.4");
        assert_eq!(loaded.approval_allow_prefixes, vec!["cargo test"]);
        assert_eq!(loaded.mcp_servers.len(), 1);
        assert_eq!(
            loaded.mcp_servers[0]
                .env
                .get("LINEAR_API_KEY")
                .map(String::as_str),
            Some("${SECRET}")
        );
        let _ = HashMap::<String, String>::new();
    }
}
