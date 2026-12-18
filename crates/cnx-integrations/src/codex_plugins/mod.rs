use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use cnx_mcp::McpServerConfig;
use cnx_policy::hooks::HookConfig;
use cnx_providers::codex_config::default_managed_data_dir;
use cnx_tools::skills::Skill;

mod discovery;
mod migration;
mod sync;
mod user_config;

pub(super) fn validate_plugin_segment(raw: &str, label: &str) -> anyhow::Result<String> {
    let trimmed = raw.trim();
    anyhow::ensure!(
        !trimmed.is_empty()
            && trimmed.len() <= 128
            && trimmed != "."
            && trimmed != ".."
            && !trimmed.starts_with('.')
            && !trimmed.contains('/')
            && !trimmed.contains('\\')
            && !trimmed.contains('\0')
            && trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-')),
        "Unsafe {label} path segment: '{raw}'"
    );
    Ok(trimmed.to_string())
}

pub(super) fn resolve_contained_plugin_subpath(root_dir: &Path, rel: &str) -> Option<PathBuf> {
    let trimmed = rel.trim().trim_start_matches("./");
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let rel_path = Path::new(trimmed);
    if rel_path.is_absolute() {
        return None;
    }
    let Ok(canon_root) = fs::canonicalize(root_dir) else {
        return None;
    };
    let mut cur = canon_root.clone();
    for comp in rel_path.components() {
        match comp {
            std::path::Component::Normal(part) => {
                if part == ".git" {
                    return None;
                }
                cur.push(part);
                match fs::symlink_metadata(&cur) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return None;
                        }
                        let Ok(c) = fs::canonicalize(&cur) else {
                            return None;
                        };
                        if !c.starts_with(&canon_root) {
                            return None;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return None,
                }
            }
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => return None,
        }
    }
    if cur == canon_root {
        return None;
    }
    if cur.exists() {
        let canon_target = fs::canonicalize(&cur).ok()?;
        if !canon_target.starts_with(&canon_root) {
            return None;
        }
        Some(canon_target)
    } else {
        Some(cur)
    }
}

pub use discovery::{
    discover_codex_plugins, discover_default_codex_plugins,
    discover_managed_and_external_codex_plugins, discover_managed_plugins,
};
pub use migration::{migrate_codex_plugins_to_managed, CodexPluginMigrationReport};
pub use sync::{
    install_local_plugins_to_managed, install_marketplace_from_url,
    install_marketplace_from_url_to_managed, install_marketplace_plugin_subpath_to_managed,
    sync_git_marketplace, sync_git_marketplace_to_managed, MarketplaceSyncOutcome,
};
pub use user_config::{
    apply_plugin_user_config_to_hook, apply_plugin_user_config_to_mcp, expand_plugin_template_vars,
    parse_plugin_user_config, resolve_plugin_data_dir, PluginUserConfigField,
    PluginUserConfigFieldType,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexPluginSource {
    #[default]
    ManagedLocal,
    ExternalCodexHome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CodexMarketplaceSourceType {
    #[default]
    Local,
    Git,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodexMarketplaceConfig {
    pub name: String,
    pub source_type: CodexMarketplaceSourceType,
    pub source: String,
    #[serde(default)]
    pub git_ref: Option<String>,
    #[serde(default)]
    pub sparse_paths: Vec<String>,
    #[serde(default)]
    pub last_updated: Option<String>,
    #[serde(default)]
    pub last_revision: Option<String>,
    #[serde(default)]
    pub source_origin: CodexPluginSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexPluginCompatibility {
    Native,
    PartialConnectorFallback {
        connector_ids: Vec<String>,
    },
    HostPrivateReplaced {
        reason: String,
        native_alternative: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodexPluginInterface {
    pub display_name: Option<String>,
    pub short_description: Option<String>,
    pub long_description: Option<String>,
    pub developer_name: Option<String>,
    pub category: Option<String>,
    pub brand_color: Option<String>,
    pub default_prompt: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginExtensionSlotContribution {
    pub slot: String,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub icon: Option<String>,
    pub status_text: Option<String>,
    pub mention_trigger: Option<String>,
    pub badge_count: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodexPluginManifest {
    pub name: String,
    pub version: String,
    pub description: String,
    pub homepage: Option<String>,
    pub repository: Option<String>,
    pub keywords: Vec<String>,
    pub skills_rel: Option<String>,
    pub mcp_servers_rel: Option<String>,
    pub apps_rel: Option<String>,
    pub interface: Option<CodexPluginInterface>,
    pub user_config: Vec<PluginUserConfigField>,
    pub extension_slots: Vec<PluginExtensionSlotContribution>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredCodexPlugin {
    pub id: String,
    pub name: String,
    pub marketplace: String,
    pub version: String,
    pub root_dir: PathBuf,
    pub manifest: CodexPluginManifest,
    pub enabled_in_codex_config: bool,
    pub compatibility: CodexPluginCompatibility,
    pub skills: Vec<Skill>,
    pub mcp_servers: Vec<McpServerConfig>,
    pub skipped_private_mcps: Vec<String>,
    pub hooks: Vec<HookConfig>,
    #[serde(default)]
    pub agents_dir: Option<PathBuf>,
    #[serde(default)]
    pub source: CodexPluginSource,
}

pub fn default_managed_plugins_dir() -> Option<PathBuf> {
    default_managed_data_dir().map(|d| d.join("plugins"))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct ManagedPluginsState {
    enabled: HashMap<String, bool>,
    marketplaces: Vec<CodexMarketplaceConfig>,
}

fn managed_state_path(managed_root: &Path) -> PathBuf {
    managed_root.join("managed_state.json")
}

pub(super) fn load_managed_plugins_state(managed_root: &Path) -> ManagedPluginsState {
    let path = managed_state_path(managed_root);
    let Ok(raw) = fs::read_to_string(&path) else {
        return ManagedPluginsState::default();
    };
    serde_json::from_str::<ManagedPluginsState>(&raw).unwrap_or_default()
}

pub(super) fn save_managed_plugins_state(
    managed_root: &Path,
    state: &ManagedPluginsState,
) -> Result<()> {
    fs::create_dir_all(managed_root)?;
    let path = managed_state_path(managed_root);
    let body = serde_json::to_string_pretty(state)?;
    fs::write(&path, body)?;
    Ok(())
}

pub fn set_managed_plugin_enabled(
    managed_root: &Path,
    plugin_id: &str,
    enabled: bool,
) -> Result<()> {
    let mut state = load_managed_plugins_state(managed_root);
    state.enabled.insert(plugin_id.to_string(), enabled);
    save_managed_plugins_state(managed_root, &state)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CodexPluginSnapshot {
    pub codex_home: PathBuf,
    pub marketplaces: Vec<CodexMarketplaceConfig>,
    pub plugins: Vec<DiscoveredCodexPlugin>,
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_providers::proxy::ProxyConfig;
    use std::process::Command;

    #[test]
    fn discovers_native_partial_connector_and_host_private_codex_plugins() {
        let home = tempfile::tempdir().unwrap();
        let codex = home.path();
        fs::write(
            codex.join("config.toml"),
            r#"
[plugins."pdf@openai-primary-runtime"]
enabled = true

[plugins."github@openai-api-curated"]
enabled = true

[plugins."browser@openai-bundled"]
enabled = true

[marketplaces.stitch-skills]
source_type = "git"
source = "https://github.com/google-labs-code/stitch-skills.git"
ref = "main"
sparse_paths = [".agents/plugins", "plugins/stitch-design"]
"#,
        )
        .unwrap();

        // 1. Native plugin with skill
        let pdf_dir = codex.join("plugins/cache/openai-primary-runtime/pdf/26.1203.11240");
        fs::create_dir_all(pdf_dir.join(".codex-plugin")).unwrap();
        fs::create_dir_all(pdf_dir.join("skills/pdf")).unwrap();
        fs::write(
            pdf_dir.join(".codex-plugin/plugin.json"),
            r#"{"name":"pdf","version":"26.1203.11240","description":"PDF tools","skills":"./skills/"}"#,
        )
        .unwrap();
        fs::write(
            pdf_dir.join("skills/pdf/SKILL.md"),
            "---\nname: PDF Master\ndescription: Inspect PDFs\n---\nFull PDF instructions.",
        )
        .unwrap();

        // 2. Partial connector fallback plugin (.app.json + .mcp.json)
        let gh_dir = codex.join("plugins/cache/openai-api-curated/github/0.1.12");
        fs::create_dir_all(gh_dir.join(".codex-plugin")).unwrap();
        fs::write(
            gh_dir.join(".codex-plugin/plugin.json"),
            r#"{"name":"github","version":"0.1.12","description":"GitHub","apps":"./.app.json","mcpServers":"./.mcp.json"}"#,
        )
        .unwrap();
        fs::write(
            gh_dir.join(".app.json"),
            r#"{"apps":{"github":{"id":"connector_123"}}}"#,
        )
        .unwrap();
        fs::write(
            gh_dir.join(".mcp.json"),
            r#"{"mcpServers":{"github":{"type":"http","url":"https://api.githubcopilot.com/mcp/","oauth":{"client_id":"Iv123"}}}}"#,
        )
        .unwrap();

        // 3. Host private bundled plugin (browser using node_repl hook)
        let br_dir = codex.join("plugins/cache/openai-bundled/browser/26.1117.31558");
        fs::create_dir_all(br_dir.join(".codex-plugin")).unwrap();
        fs::write(
            br_dir.join(".codex-plugin/plugin.json"),
            r#"{"name":"browser","version":"26.1117.31558","description":"Browser","hooks":{"hooks":{"Stop":[{"hooks":[{"type":"mcp_tool","server":"node_repl","tool":"turn_ended"}]}]}}}"#,
        )
        .unwrap();

        let snap = discover_codex_plugins(codex);
        assert_eq!(snap.marketplaces.len(), 1);
        assert_eq!(snap.marketplaces[0].name, "stitch-skills");
        assert_eq!(snap.plugins.len(), 3);

        let pdf = snap.plugins.iter().find(|p| p.name == "pdf").unwrap();
        assert_eq!(pdf.compatibility, CodexPluginCompatibility::Native);
        assert_eq!(pdf.skills.len(), 1);
        assert!(pdf.enabled_in_codex_config);

        let gh = snap.plugins.iter().find(|p| p.name == "github").unwrap();
        assert!(matches!(
            gh.compatibility,
            CodexPluginCompatibility::PartialConnectorFallback { .. }
        ));
        assert_eq!(gh.mcp_servers.len(), 1);
        assert_eq!(gh.mcp_servers[0].oauth.as_ref().unwrap().client_id, "Iv123");

        let br = snap.plugins.iter().find(|p| p.name == "browser").unwrap();
        assert!(matches!(
            br.compatibility,
            CodexPluginCompatibility::HostPrivateReplaced { .. }
        ));

        let overrides = HashMap::new();
        assert!(!snap.is_plugin_effectively_enabled(br, &overrides));
        assert!(snap.is_plugin_effectively_enabled(pdf, &overrides));
        assert_eq!(snap.active_skills(&overrides).len(), 1);
        assert_eq!(snap.active_mcp_servers(&overrides).len(), 1);
    }

    #[test]
    fn syncs_plugins_from_local_git_marketplace_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("upstream-mp");
        let plugin_src = repo.join("plugins/demo-tool");
        fs::create_dir_all(plugin_src.join(".codex-plugin")).unwrap();
        fs::create_dir_all(plugin_src.join("skills/lint")).unwrap();
        fs::write(
            plugin_src.join(".codex-plugin/plugin.json"),
            r#"{"name":"demo-tool","version":"1.2.3","description":"Demo","skills":"./skills/"}"#,
        )
        .unwrap();
        fs::write(
            plugin_src.join("skills/lint/SKILL.md"),
            "---\nname: Demo Lint\ndescription: Lint things\n---\nBody",
        )
        .unwrap();

        let git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["add", "."]);
        git(&["commit", "-m", "init"]);

        let codex_home = tmp.path().join("codex-home");
        fs::create_dir_all(&codex_home).unwrap();

        let outcome = install_marketplace_from_url(
            &codex_home,
            Some("demo-mp"),
            repo.to_str().unwrap(),
            None,
            &ProxyConfig::default(),
        )
        .unwrap();
        assert_eq!(outcome.marketplace_name, "demo-mp");
        assert_eq!(outcome.installed_plugins, vec!["demo-tool@demo-mp"]);

        let snap = discover_codex_plugins(&codex_home);
        assert_eq!(snap.plugins.len(), 1);
        assert_eq!(snap.plugins[0].id, "demo-tool@demo-mp");
        assert_eq!(snap.plugins[0].skills.len(), 1);
    }

    #[test]
    fn migrates_plugins_to_managed_and_survives_codex_home_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let codex_home = tmp.path().join("codex-home");
        let managed_root = tmp.path().join("managed-plugins");

        let plugin_dir = codex_home.join("plugins/cache/curated/helper/1.0.0");
        fs::create_dir_all(plugin_dir.join(".codex-plugin")).unwrap();
        fs::create_dir_all(plugin_dir.join("skills/check")).unwrap();
        fs::create_dir_all(plugin_dir.join("agents")).unwrap();
        fs::write(
            codex_home.join("config.toml"),
            r#"
[plugins."helper@curated"]
enabled = true

[marketplaces.curated]
source_type = "git"
source = "https://github.com/example/curated.git"
"#,
        )
        .unwrap();
        fs::write(
            plugin_dir.join(".codex-plugin/plugin.json"),
            r#"{"name":"helper","version":"1.0.0","description":"Helper","skills":"./skills/","mcpServers":"./.mcp.json","hooks":{"hooks":{"PreToolUse":[{"matcher":"bash","hooks":[{"type":"command","command":"${CLAUDE_PLUGIN_ROOT}/hook.sh"}]}]}}}"#,
        )
        .unwrap();
        fs::write(
            plugin_dir.join("skills/check/SKILL.md"),
            "---\nname: Check\ndescription: Check code\n---\nRun checks.",
        )
        .unwrap();
        fs::write(plugin_dir.join("agents/reviewer.md"), "# Reviewer").unwrap();
        fs::write(plugin_dir.join("server.js"), "console.log('ok')").unwrap();
        fs::write(
            plugin_dir.join(".mcp.json"),
            r#"{"mcpServers":{"helper-mcp":{"command":"node","args":["./server.js","${CLAUDE_PLUGIN_ROOT}/extra"],"env":{"PLUGIN_DIR":"${CODEX_PLUGIN_ROOT}"}}}}"#,
        )
        .unwrap();

        let report = migrate_codex_plugins_to_managed(&codex_home, &managed_root, None).unwrap();
        assert_eq!(report.migrated_plugins, 1);
        assert_eq!(report.migrated_marketplaces, 1);
        assert_eq!(report.migrated_plugin_ids, vec!["helper@curated"]);

        fs::remove_dir_all(&codex_home).unwrap();
        assert!(!codex_home.exists());

        let snap = discover_managed_and_external_codex_plugins(
            Some(&managed_root),
            Some(&codex_home),
            true,
        );
        assert_eq!(snap.plugins.len(), 1);
        let p = &snap.plugins[0];
        assert_eq!(p.source, CodexPluginSource::ManagedLocal);
        assert!(p.enabled_in_codex_config);
        assert_eq!(p.skills.len(), 1);
        assert!(p
            .agents_dir
            .as_ref()
            .is_some_and(|d| d.starts_with(&managed_root)));
        assert_eq!(p.hooks.len(), 1);
        assert!(p.hooks[0]
            .command
            .starts_with(&managed_root.to_string_lossy().to_string()));
        assert_eq!(p.mcp_servers.len(), 1);
        assert!(p.mcp_servers[0].args[0].starts_with(&managed_root.to_string_lossy().to_string()));
        assert!(!p.mcp_servers[0].args[1].contains("${CLAUDE_PLUGIN_ROOT}"));
        assert_eq!(
            p.mcp_servers[0].env.get("PLUGIN_DIR").map(String::as_str),
            Some(p.root_dir.to_string_lossy().as_ref())
        );
        assert_eq!(snap.marketplaces.len(), 1);
        assert_eq!(
            snap.marketplaces[0].source_origin,
            CodexPluginSource::ManagedLocal
        );
    }

    #[test]
    fn installs_marketplace_to_managed_without_external_codex_home() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("upstream-mp");
        let plugin_src = repo.join("plugins/solo");
        fs::create_dir_all(plugin_src.join(".codex-plugin")).unwrap();
        fs::write(
            plugin_src.join(".codex-plugin/plugin.json"),
            r#"{"name":"solo","version":"0.2.0","description":"Solo plugin"}"#,
        )
        .unwrap();

        let git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success());
        };
        git(&["init"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["add", "."]);
        git(&["commit", "-m", "init"]);

        let managed_root = tmp.path().join("managed-plugins");
        let missing_codex = tmp.path().join("nonexistent-codex");
        let outcome = install_marketplace_from_url_to_managed(
            &managed_root,
            Some("solo-mp"),
            repo.to_str().unwrap(),
            None,
            &ProxyConfig::default(),
        )
        .unwrap();
        assert_eq!(outcome.installed_plugins, vec!["solo@solo-mp"]);
        assert!(!missing_codex.exists());

        let snap = discover_managed_and_external_codex_plugins(
            Some(&managed_root),
            Some(&missing_codex),
            true,
        );
        assert_eq!(snap.plugins.len(), 1);
        assert_eq!(snap.plugins[0].source, CodexPluginSource::ManagedLocal);
        assert!(snap.plugins[0].enabled_in_codex_config);
        assert_eq!(snap.marketplaces.len(), 1);
        assert_eq!(
            snap.marketplaces[0].source_origin,
            CodexPluginSource::ManagedLocal
        );
    }

    #[test]
    fn rejects_option_injection_in_marketplace_git_sync() {
        let tmp = tempfile::tempdir().unwrap();
        let bad_url = install_marketplace_from_url_to_managed(
            tmp.path(),
            Some("bad"),
            "-u/bin/sh",
            None,
            &cnx_providers::proxy::ProxyConfig::default(),
        );
        assert!(bad_url.is_err());

        let bad_ref = install_marketplace_from_url_to_managed(
            tmp.path(),
            Some("bad2"),
            "https://github.com/example/repo.git",
            Some("--upload-pack=evil"),
            &cnx_providers::proxy::ProxyConfig::default(),
        );
        assert!(bad_ref.is_err());
    }

    #[test]
    fn rejects_traversal_plugin_segments_and_symlink_escape_subpaths() {
        assert!(validate_plugin_segment("../evil", "plugin name").is_err());
        assert!(validate_plugin_segment(".hidden", "plugin name").is_err());
        assert!(validate_plugin_segment("a/b", "version").is_err());
        assert!(validate_plugin_segment("", "marketplace").is_err());
        assert_eq!(
            validate_plugin_segment("my-plugin_v1.0.2+build", "plugin name").unwrap(),
            "my-plugin_v1.0.2+build"
        );

        let tmp = tempfile::tempdir().unwrap();
        let plugin_root = tmp.path().join("plugin");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(plugin_root.join(".codex-plugin")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.mcp.json"), "{}").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, plugin_root.join("linked_skills")).unwrap();
            assert!(resolve_contained_plugin_subpath(&plugin_root, "linked_skills").is_none());
        }
        assert!(resolve_contained_plugin_subpath(&plugin_root, "../../etc/passwd").is_none());
        assert!(resolve_contained_plugin_subpath(&plugin_root, ".git/config").is_none());
        assert!(resolve_contained_plugin_subpath(&plugin_root, "skills").is_some());
    }

    #[test]
    fn installs_local_plugin_directory_without_git_or_external_codex() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("offline-bundle");
        let plugin_dir = src.join("local-helper");
        fs::create_dir_all(plugin_dir.join(".codex-plugin")).unwrap();
        fs::create_dir_all(plugin_dir.join("skills/lint")).unwrap();
        fs::write(
            plugin_dir.join(".codex-plugin/plugin.json"),
            r#"{"name":"local-helper","version":"0.2.0","description":"Offline plugin"}"#,
        )
        .unwrap();
        fs::write(plugin_dir.join("skills/lint/SKILL.md"), "# Lint\n").unwrap();

        let managed_root = tmp.path().join("managed");
        let missing_codex = tmp.path().join("no-codex");
        let outcome =
            install_local_plugins_to_managed(&managed_root, Some("local-pack"), &src).unwrap();
        assert_eq!(outcome.marketplace_name, "local-pack");
        assert_eq!(outcome.installed_plugins, vec!["local-helper@local-pack"]);

        let snap = discover_managed_and_external_codex_plugins(
            Some(&managed_root),
            Some(&missing_codex),
            true,
        );
        assert_eq!(snap.plugins.len(), 1);
        assert_eq!(snap.plugins[0].name, "local-helper");
        assert_eq!(snap.plugins[0].skills.len(), 1);
        assert!(snap.plugins[0].enabled_in_codex_config);
    }

    #[test]
    fn installs_single_plugin_subpath_from_multi_plugin_git_marketplace() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("multi-mp");
        for name in ["dev-quality-pack", "openxml-word"] {
            let pdir = repo.join("plugins").join(name);
            fs::create_dir_all(pdir.join(".codex-plugin")).unwrap();
            fs::write(
                pdir.join(".codex-plugin/plugin.json"),
                format!(r#"{{"name":"{name}","version":"1.0.0","description":"{name}"}}"#),
            )
            .unwrap();
        }
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success());
        };
        git(&["init"]);
        git(&["config", "core.autocrlf", "false"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["add", "."]);
        git(&["commit", "-m", "init"]);

        let managed_root = tmp.path().join("managed-plugins");
        let missing_codex = tmp.path().join("no-codex");
        let outcome = install_marketplace_plugin_subpath_to_managed(
            &managed_root,
            Some("curated-mp"),
            repo.to_str().unwrap(),
            None,
            Some("plugins/openxml-word"),
            &ProxyConfig::default(),
        )
        .unwrap();
        assert_eq!(outcome.installed_plugins, vec!["openxml-word@curated-mp"]);

        let snap = discover_managed_and_external_codex_plugins(
            Some(&managed_root),
            Some(&missing_codex),
            true,
        );
        assert_eq!(snap.plugins.len(), 1);
        assert_eq!(snap.plugins[0].name, "openxml-word");
        assert_eq!(
            snap.marketplaces[0].sparse_paths,
            vec!["plugins/openxml-word"]
        );
    }

    #[test]
    fn bundled_optional_vertical_plugin_packs_discover_cleanly() {
        let workspace_plugins = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("plugins");
        let managed = tempfile::tempdir().unwrap();
        let outcome = install_local_plugins_to_managed(
            managed.path(),
            Some("optional-verticals"),
            &workspace_plugins,
        )
        .unwrap();
        assert!(outcome
            .installed_plugins
            .contains(&"component-datasheet-sop@optional-verticals".to_string()));
        assert!(outcome
            .installed_plugins
            .contains(&"mimosa-security-guard@optional-verticals".to_string()));
        let snap = discover_managed_and_external_codex_plugins(Some(managed.path()), None, false);
        let p = snap
            .plugins
            .iter()
            .find(|p| p.name == "component-datasheet-sop")
            .expect("component-datasheet-sop discovered");
        assert_eq!(p.skills.len(), 1);
        let mimosa = snap
            .plugins
            .iter()
            .find(|p| p.name == "mimosa-security-guard")
            .expect("mimosa-security-guard discovered");
        assert_eq!(mimosa.skills.len(), 1);
        assert_eq!(mimosa.hooks.len(), 3);
    }
}
