use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

use super::discovery::discover_codex_plugins;
use super::sync::copy_dir_recursive;
use super::{
    load_managed_plugins_state, resolve_contained_plugin_subpath, save_managed_plugins_state,
    validate_plugin_segment, CodexPluginCompatibility, CodexPluginSource,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodexPluginMigrationReport {
    pub migrated_plugins: usize,
    pub migrated_marketplaces: usize,
    pub skipped_private: usize,
    pub migrated_plugin_ids: Vec<String>,
}

fn rewrite_migrated_plugin_paths(
    dest_dir: &Path,
    old_root: &Path,
    old_codex_home: &Path,
    managed_plugins_root: &Path,
    mcp_servers_rel: Option<&str>,
) {
    let old_root_str = old_root.to_string_lossy();
    let new_root_str = dest_dir.to_string_lossy();
    let old_home_str = old_codex_home.to_string_lossy();
    let new_home_str = managed_plugins_root.to_string_lossy();

    let mut candidates = vec![
        dest_dir.join(".mcp.json"),
        dest_dir.join(".codex-plugin").join("plugin.json"),
        dest_dir.join("plugin.json"),
    ];
    if let Some(rel) = mcp_servers_rel.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(contained) = resolve_contained_plugin_subpath(dest_dir, rel) {
            candidates.push(contained);
        }
    }
    for file in candidates {
        let Ok(meta) = fs::symlink_metadata(&file) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&file) else {
            continue;
        };
        let mut updated = raw.replace(old_root_str.as_ref(), new_root_str.as_ref());
        if !old_home_str.is_empty() {
            updated = updated.replace(old_home_str.as_ref(), new_home_str.as_ref());
        }
        if updated != raw {
            let _ = fs::write(&file, updated);
        }
    }
}

pub fn migrate_codex_plugins_to_managed(
    external_codex_home: &Path,
    managed_plugins_root: &Path,
    plugin_ids: Option<&[String]>,
) -> Result<CodexPluginMigrationReport> {
    let ext = discover_codex_plugins(external_codex_home);
    let mut report = CodexPluginMigrationReport::default();
    let mut state = load_managed_plugins_state(managed_plugins_root);
    let mut needed_marketplaces = std::collections::HashSet::new();

    for plugin in &ext.plugins {
        if let Some(filter) = plugin_ids {
            if !filter.iter().any(|id| id == &plugin.id) {
                continue;
            }
        }
        if matches!(
            plugin.compatibility,
            CodexPluginCompatibility::HostPrivateReplaced { .. }
        ) {
            report.skipped_private += 1;
            continue;
        }
        let mp_seg = validate_plugin_segment(&plugin.marketplace, "marketplace")?;
        let name_seg = validate_plugin_segment(&plugin.name, "plugin name")?;
        let ver_seg = validate_plugin_segment(&plugin.version, "plugin version")?;
        let dest_dir = managed_plugins_root
            .join("cache")
            .join(&mp_seg)
            .join(&name_seg)
            .join(&ver_seg);
        let stage_dir = managed_plugins_root
            .join("cache")
            .join(&mp_seg)
            .join(&name_seg)
            .join(format!(".staging-migrate-{ver_seg}"));
        let _ = fs::remove_dir_all(&stage_dir);
        copy_dir_recursive(&plugin.root_dir, &stage_dir)?;
        let _ = fs::remove_dir_all(&dest_dir);
        fs::rename(&stage_dir, &dest_dir)?;

        rewrite_migrated_plugin_paths(
            &dest_dir,
            &plugin.root_dir,
            external_codex_home,
            managed_plugins_root,
            plugin.manifest.mcp_servers_rel.as_deref(),
        );

        state
            .enabled
            .insert(plugin.id.clone(), plugin.enabled_in_codex_config);
        needed_marketplaces.insert(plugin.marketplace.clone());
        report.migrated_plugins += 1;
        report.migrated_plugin_ids.push(plugin.id.clone());
    }

    for mp in ext.marketplaces {
        if plugin_ids.is_some() && !needed_marketplaces.contains(&mp.name) {
            continue;
        }
        let mut local_mp = mp;
        local_mp.source_origin = CodexPluginSource::ManagedLocal;
        if let Some(existing) = state
            .marketplaces
            .iter_mut()
            .find(|m| m.name == local_mp.name)
        {
            *existing = local_mp;
        } else {
            state.marketplaces.push(local_mp);
            report.migrated_marketplaces += 1;
        }
    }

    save_managed_plugins_state(managed_plugins_root, &state)?;
    Ok(report)
}
