//! Discovery, compatibility analysis, and Git marketplace syncing for Codex plugins
//! (`~/.codex/config.toml` `[plugins]` / `[marketplaces]` and `~/.codex/plugins/cache/`).

use crate::codex_config::{default_codex_dir, default_managed_data_dir};
use crate::hooks::{HookConfig, HookEvent, HookKind};
use crate::mcp::{parse_mcp_json, McpServerConfig};
use crate::proxy::ProxyConfig;
use crate::skills::{Skill, SkillCategory};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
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
struct ManagedPluginsState {
    enabled: HashMap<String, bool>,
    marketplaces: Vec<CodexMarketplaceConfig>,
}

fn managed_state_path(managed_root: &Path) -> PathBuf {
    managed_root.join("managed_state.json")
}

fn load_managed_plugins_state(managed_root: &Path) -> ManagedPluginsState {
    let path = managed_state_path(managed_root);
    let Ok(raw) = fs::read_to_string(&path) else {
        return ManagedPluginsState::default();
    };
    serde_json::from_str::<ManagedPluginsState>(&raw).unwrap_or_default()
}

fn save_managed_plugins_state(managed_root: &Path, state: &ManagedPluginsState) -> Result<()> {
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

impl CodexPluginSnapshot {
    pub fn is_plugin_effectively_enabled(
        &self,
        plugin: &DiscoveredCodexPlugin,
        overrides: &HashMap<String, bool>,
    ) -> bool {
        if matches!(
            plugin.compatibility,
            CodexPluginCompatibility::HostPrivateReplaced { .. }
        ) {
            return false;
        }
        overrides
            .get(&plugin.id)
            .copied()
            .unwrap_or(plugin.enabled_in_codex_config)
    }

    pub fn active_skills(&self, overrides: &HashMap<String, bool>) -> Vec<Skill> {
        let mut out = Vec::new();
        for p in &self.plugins {
            if self.is_plugin_effectively_enabled(p, overrides) {
                out.extend(p.skills.iter().cloned());
            }
        }
        out
    }

    pub fn active_mcp_servers(&self, overrides: &HashMap<String, bool>) -> Vec<McpServerConfig> {
        let mut out = Vec::new();
        for p in &self.plugins {
            if self.is_plugin_effectively_enabled(p, overrides) {
                out.extend(p.mcp_servers.iter().cloned());
            }
        }
        out
    }

    pub fn active_hooks(&self, overrides: &HashMap<String, bool>) -> Vec<HookConfig> {
        let mut out = Vec::new();
        for p in &self.plugins {
            if self.is_plugin_effectively_enabled(p, overrides) {
                out.extend(p.hooks.iter().cloned());
            }
        }
        out
    }

    pub fn active_agent_dirs(&self, overrides: &HashMap<String, bool>) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for p in &self.plugins {
            if self.is_plugin_effectively_enabled(p, overrides) {
                if let Some(dir) = &p.agents_dir {
                    out.push(dir.clone());
                }
            }
        }
        out
    }
}

pub fn discover_default_codex_plugins() -> Option<CodexPluginSnapshot> {
    let dir = default_codex_dir()?;
    if !dir.is_dir() {
        return None;
    }
    Some(discover_codex_plugins(&dir))
}

fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "item".into()
    } else {
        trimmed
    }
}

fn parse_codex_config_plugins_and_marketplaces(
    codex_home: &Path,
) -> (HashMap<String, bool>, Vec<CodexMarketplaceConfig>, Vec<String>) {
    let mut enabled_map = HashMap::new();
    let mut marketplaces = Vec::new();
    let mut warnings = Vec::new();

    let config_path = codex_home.join("config.toml");
    let Ok(raw) = fs::read_to_string(&config_path) else {
        return (enabled_map, marketplaces, warnings);
    };
    let doc = match toml::from_str::<toml::Value>(&raw) {
        Ok(d) => d,
        Err(err) => {
            warnings.push(format!("Failed to parse {}: {err}", config_path.display()));
            return (enabled_map, marketplaces, warnings);
        }
    };

    if let Some(plugins_tbl) = doc.get("plugins").and_then(|v| v.as_table()) {
        for (key, val) in plugins_tbl {
            if let Some(enabled) = val.get("enabled").and_then(|v| v.as_bool()) {
                enabled_map.insert(key.clone(), enabled);
            }
        }
    }

    if let Some(mp_tbl) = doc.get("marketplaces").and_then(|v| v.as_table()) {
        for (name, val) in mp_tbl {
            let Some(tbl) = val.as_table() else {
                continue;
            };
            let source_type_str = tbl
                .get("source_type")
                .and_then(|v| v.as_str())
                .unwrap_or("local");
            let source_type = if source_type_str.eq_ignore_ascii_case("git") {
                CodexMarketplaceSourceType::Git
            } else {
                CodexMarketplaceSourceType::Local
            };
            let source = tbl
                .get("source")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let git_ref = tbl
                .get("ref")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let sparse_paths = tbl
                .get("sparse_paths")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let last_updated = tbl
                .get("last_updated")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let last_revision = tbl
                .get("last_revision")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            marketplaces.push(CodexMarketplaceConfig {
                name: name.clone(),
                source_type,
                source,
                git_ref,
                sparse_paths,
                last_updated,
                last_revision,
                source_origin: CodexPluginSource::ExternalCodexHome,
            });
        }
        marketplaces.sort_by(|a, b| a.name.cmp(&b.name));
    }

    (enabled_map, marketplaces, warnings)
}

fn pick_latest_version_dir(plugin_dir: &Path) -> Option<(String, PathBuf)> {
    let entries = fs::read_dir(plugin_dir).ok()?;
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut latest_symlink: Option<(String, PathBuf)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "latest" {
            latest_symlink = Some((name, p));
            continue;
        }
        dirs.push((name, p));
    }
    if dirs.is_empty() {
        return latest_symlink;
    }
    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    dirs.pop()
}

fn parse_manifest(root_dir: &Path) -> Option<(CodexPluginManifest, Value)> {
    let candidates = [
        root_dir.join(".codex-plugin").join("plugin.json"),
        root_dir.join("plugin.json"),
    ];
    for path in candidates {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let iface = val.get("interface").and_then(Value::as_object).map(|obj| {
            let str_opt = |k: &str| {
                obj.get(k)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            CodexPluginInterface {
                display_name: str_opt("displayName"),
                short_description: str_opt("shortDescription"),
                long_description: str_opt("longDescription"),
                developer_name: str_opt("developerName"),
                category: str_opt("category"),
                brand_color: str_opt("brandColor"),
                default_prompt: obj
                    .get("defaultPrompt")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
            }
        });
        let manifest = CodexPluginManifest {
            name: val
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            version: val
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("0.0.0")
                .trim()
                .to_string(),
            description: val
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            homepage: val
                .get("homepage")
                .and_then(Value::as_str)
                .map(str::to_string),
            repository: val
                .get("repository")
                .and_then(Value::as_str)
                .map(str::to_string),
            keywords: val
                .get("keywords")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            skills_rel: val
                .get("skills")
                .and_then(Value::as_str)
                .map(str::to_string),
            mcp_servers_rel: val
                .get("mcpServers")
                .and_then(Value::as_str)
                .map(str::to_string),
            apps_rel: val.get("apps").and_then(Value::as_str).map(str::to_string),
            interface: iface,
        };
        return Some((manifest, val));
    }
    None
}

fn load_plugin_skills(
    plugin_id: &str,
    marketplace: &str,
    plugin_name: &str,
    root_dir: &Path,
    skills_rel: Option<&str>,
) -> Vec<Skill> {
    let skills_dir = match skills_rel {
        Some(rel) if !rel.trim().is_empty() => root_dir.join(rel.trim()),
        _ => root_dir.join("skills"),
    };
    let Ok(rd) = fs::read_dir(&skills_dir) else {
        return Vec::new();
    };
    let mut subdirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();

    let mut out = Vec::new();
    for dir in subdirs {
        let skill_md = dir.join("SKILL.md");
        let Ok(raw) = fs::read_to_string(&skill_md) else {
            continue;
        };
        let folder = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("skill")
            .to_string();
        let parsed = crate::skills::parse_skill_markdown_frontmatter(&raw, &folder);
        let id = format!(
            "plugin-{}-{}-{}",
            slugify(marketplace),
            slugify(plugin_name),
            slugify(&folder)
        );
        let snippet = format!(
            "### Skill: {} (id: `{id}`, plugin: `{plugin_id}`)\n{}\n(使用 `read_skill` 工具并传入 `id=\"{id}\"` 加载完整说明、脚本与参考文件。)",
            parsed.name_zh, parsed.description_zh
        );
        let snippet_en = format!(
            "### Skill: {} (id: `{id}`, plugin: `{plugin_id}`)\n{}\n(Use tool `read_skill` with `id=\"{id}\"` to load full instructions, scripts, and references.)",
            parsed.name_en, parsed.description_en
        );
        out.push(Skill {
            id,
            name: parsed.name_zh,
            name_en: parsed.name_en,
            category: SkillCategory::General,
            icon: "🧩".into(),
            description: parsed.description_zh,
            description_en: parsed.description_en,
            system_prompt_snippet: snippet,
            system_prompt_snippet_en: snippet_en,
            cli_examples: Vec::new(),
            source_path: Some(skill_md),
            plugin_id: Some(plugin_id.to_string()),
        });
    }
    out
}

fn load_plugin_connector_ids(root_dir: &Path, apps_rel: Option<&str>) -> Vec<String> {
    let path = match apps_rel {
        Some(rel) if !rel.trim().is_empty() => root_dir.join(rel.trim()),
        _ => root_dir.join(".app.json"),
    };
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let Some(apps_obj) = val.get("apps").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for (k, v) in apps_obj {
        if let Some(id) = v.get("id").and_then(Value::as_str) {
            ids.push(format!("{k}:{id}"));
        } else {
            ids.push(k.clone());
        }
    }
    ids
}

fn parse_plugin_hooks(
    plugin_id: &str,
    manifest_val: &Value,
    root_dir: &Path,
) -> (Vec<HookConfig>, bool) {
    let mut hooks = Vec::new();
    let mut uses_node_repl = false;
    let root_str = root_dir.to_string_lossy();

    let Some(hooks_obj) = manifest_val
        .get("hooks")
        .and_then(|h| h.get("hooks").or(Some(h)))
        .and_then(Value::as_object)
    else {
        return (hooks, false);
    };

    for (event_name, entries_val) in hooks_obj {
        let Some(event) = (match event_name.as_str() {
            "PreToolUse" => Some(HookEvent::PreToolUse),
            "PostToolUse" => Some(HookEvent::PostToolUse),
            "Stop" | "Interrupt" | "SubagentStop" => Some(HookEvent::Stop),
            "WorktreeCreate" => Some(HookEvent::WorktreeCreate),
            _ => None,
        }) else {
            continue;
        };
        let Some(groups) = entries_val.as_array() else {
            continue;
        };
        for (g_idx, group) in groups.iter().enumerate() {
            let matcher = group
                .get("matcher")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let Some(inner_hooks) = group.get("hooks").and_then(Value::as_array) else {
                continue;
            };
            for (h_idx, item) in inner_hooks.iter().enumerate() {
                let kind_str = item
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("command");
                let id = format!("plugin-{plugin_id}-{event_name}-{g_idx}-{h_idx}");
                if kind_str == "mcp_tool" {
                    let server = item
                        .get("server")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let tool = item
                        .get("tool")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if server.eq_ignore_ascii_case("node_repl") {
                        uses_node_repl = true;
                        continue;
                    }
                    if !server.is_empty() && !tool.is_empty() {
                        hooks.push(HookConfig {
                            id,
                            name: format!("{plugin_id} ({event_name}: {server}.{tool})"),
                            event,
                            tool_matcher: matcher.clone(),
                            command: String::new(),
                            timeout_secs: 30,
                            block_on_failure: false,
                            enabled: true,
                            kind: HookKind::McpTool,
                            mcp_server: Some(server),
                            mcp_tool: Some(tool),
                            mcp_input_template: item.get("input").cloned(),
                        });
                    }
                } else if let Some(command) = item
                    .get("command")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let expanded_command = command
                        .replace("${CLAUDE_PLUGIN_ROOT}", root_str.as_ref())
                        .replace("${CODEX_PLUGIN_ROOT}", root_str.as_ref());
                    hooks.push(HookConfig {
                        id,
                        name: format!("{plugin_id} ({event_name})"),
                        event,
                        tool_matcher: matcher.clone(),
                        command: expanded_command,
                        timeout_secs: 30,
                        block_on_failure: false,
                        enabled: true,
                        kind: HookKind::Command,
                        mcp_server: None,
                        mcp_tool: None,
                        mcp_input_template: None,
                    });
                }
            }
        }
    }

    (hooks, uses_node_repl)
}

fn classify_plugin_compatibility(
    marketplace: &str,
    name: &str,
    uses_node_repl: bool,
    skipped_private_mcps: &[String],
    skills: &[Skill],
    mcp_servers: &[McpServerConfig],
    connector_ids: &[String],
) -> CodexPluginCompatibility {
    if marketplace == "openai-bundled" {
        let native_alt = match name {
            "browser" | "chrome" => Some("Native CDP Browser (`browser` tool)"),
            "computer-use" | "unified-computer-use" => {
                Some("Native Desktop Automation (`desktop` tool)")
            }
            "codex-app-tools" => Some("Native Multi-Session & Workflow Tools"),
            _ => None,
        };
        if let Some(alt) = native_alt {
            return CodexPluginCompatibility::HostPrivateReplaced {
                reason: "Relies on ChatGPT.app private host runtime / IPC pipes".into(),
                native_alternative: alt.into(),
            };
        }
    }
    if (uses_node_repl || !skipped_private_mcps.is_empty())
        && skills.is_empty()
        && mcp_servers.is_empty()
    {
        return CodexPluginCompatibility::HostPrivateReplaced {
            reason: "Relies on private Codex host MCP (`node_repl` / `codex_app`)".into(),
            native_alternative: "Native Browser / Desktop / Workflow tools".into(),
        };
    }
    if !connector_ids.is_empty() {
        return CodexPluginCompatibility::PartialConnectorFallback {
            connector_ids: connector_ids.to_vec(),
        };
    }
    CodexPluginCompatibility::Native
}

fn scan_plugins_cache_dir(
    cache_dir: &Path,
    enabled_map: &HashMap<String, bool>,
    source: CodexPluginSource,
    default_enabled_when_missing: bool,
) -> (Vec<DiscoveredCodexPlugin>, Vec<String>) {
    let mut plugins = Vec::new();
    let mut warnings = Vec::new();

    if let Ok(mp_entries) = fs::read_dir(cache_dir) {
        let mut mp_dirs: Vec<PathBuf> = mp_entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        mp_dirs.sort();

        for mp_dir in mp_dirs {
            let marketplace = mp_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_string();
            let Ok(plugin_entries) = fs::read_dir(&mp_dir) else {
                continue;
            };
            let mut plugin_dirs: Vec<PathBuf> = plugin_entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            plugin_dirs.sort();

            for plugin_dir in plugin_dirs {
                let folder_plugin_name = plugin_dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("plugin")
                    .to_string();
                let Some((dir_ver, version_dir)) = pick_latest_version_dir(&plugin_dir) else {
                    continue;
                };
                let Some((mut manifest, manifest_val)) = parse_manifest(&version_dir) else {
                    continue;
                };
                if manifest.name.is_empty() {
                    manifest.name = folder_plugin_name.clone();
                }
                if manifest.version.is_empty() || manifest.version == "0.0.0" {
                    manifest.version = dir_ver;
                }
                let plugin_id = format!("{}@{}", manifest.name, marketplace);
                let enabled_in_codex_config = enabled_map
                    .get(&plugin_id)
                    .copied()
                    .unwrap_or(default_enabled_when_missing);

                let skills = load_plugin_skills(
                    &plugin_id,
                    &marketplace,
                    &manifest.name,
                    &version_dir,
                    manifest.skills_rel.as_deref(),
                );

                let mcp_path = match manifest.mcp_servers_rel.as_deref() {
                    Some(rel) if !rel.trim().is_empty() => version_dir.join(rel.trim()),
                    _ => version_dir.join(".mcp.json"),
                };
                let mut mcp_servers = Vec::new();
                let mut skipped_private_mcps = Vec::new();
                if let Ok(raw_mcp) = fs::read_to_string(&mcp_path) {
                    let parsed = parse_mcp_json(
                        &raw_mcp,
                        Some(&version_dir),
                        &format!("codex_plugin:{plugin_id}"),
                    );
                    mcp_servers = parsed.servers;
                    skipped_private_mcps = parsed
                        .skipped_private
                        .into_iter()
                        .map(|(n, _)| n)
                        .collect();
                }

                let connector_ids =
                    load_plugin_connector_ids(&version_dir, manifest.apps_rel.as_deref());
                let (hooks, uses_node_repl) =
                    parse_plugin_hooks(&plugin_id, &manifest_val, &version_dir);
                let compatibility = classify_plugin_compatibility(
                    &marketplace,
                    &manifest.name,
                    uses_node_repl,
                    &skipped_private_mcps,
                    &skills,
                    &mcp_servers,
                    &connector_ids,
                );

                let agents_dir = {
                    let cand = version_dir.join("agents");
                    cand.is_dir().then_some(cand)
                };

                plugins.push(DiscoveredCodexPlugin {
                    id: plugin_id,
                    name: manifest.name.clone(),
                    marketplace: marketplace.clone(),
                    version: manifest.version.clone(),
                    root_dir: version_dir,
                    manifest,
                    enabled_in_codex_config,
                    compatibility,
                    skills,
                    mcp_servers,
                    skipped_private_mcps,
                    hooks,
                    agents_dir,
                    source,
                });
            }
        }
    } else if cache_dir.exists() {
        warnings.push(format!("Unable to read {}", cache_dir.display()));
    }

    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    (plugins, warnings)
}

pub fn discover_codex_plugins(codex_home: &Path) -> CodexPluginSnapshot {
    let (enabled_map, marketplaces, mut warnings) =
        parse_codex_config_plugins_and_marketplaces(codex_home);
    let cache_dir = codex_home.join("plugins").join("cache");
    let (plugins, scan_warnings) = scan_plugins_cache_dir(
        &cache_dir,
        &enabled_map,
        CodexPluginSource::ExternalCodexHome,
        false,
    );
    warnings.extend(scan_warnings);
    CodexPluginSnapshot {
        codex_home: codex_home.to_path_buf(),
        marketplaces,
        plugins,
        warnings,
    }
}

pub fn discover_managed_plugins(managed_plugins_root: &Path) -> CodexPluginSnapshot {
    let state = load_managed_plugins_state(managed_plugins_root);
    let cache_dir = managed_plugins_root.join("cache");
    let (plugins, warnings) = scan_plugins_cache_dir(
        &cache_dir,
        &state.enabled,
        CodexPluginSource::ManagedLocal,
        true,
    );
    let mut marketplaces = state.marketplaces;
    for mp in &mut marketplaces {
        mp.source_origin = CodexPluginSource::ManagedLocal;
    }
    marketplaces.sort_by(|a, b| a.name.cmp(&b.name));
    CodexPluginSnapshot {
        codex_home: managed_plugins_root.to_path_buf(),
        marketplaces,
        plugins,
        warnings,
    }
}

pub fn discover_managed_and_external_codex_plugins(
    managed_plugins_root: Option<&Path>,
    external_codex_home: Option<&Path>,
    include_external: bool,
) -> CodexPluginSnapshot {
    let mut plugins_by_id: HashMap<String, DiscoveredCodexPlugin> = HashMap::new();
    let mut marketplaces_by_name: HashMap<String, CodexMarketplaceConfig> = HashMap::new();
    let mut warnings = Vec::new();
    let mut primary_root = PathBuf::new();

    if let Some(ext_home) = external_codex_home.filter(|p| include_external && p.is_dir()) {
        let ext = discover_codex_plugins(ext_home);
        primary_root = ext.codex_home;
        warnings.extend(ext.warnings);
        for mp in ext.marketplaces {
            marketplaces_by_name.insert(mp.name.clone(), mp);
        }
        for p in ext.plugins {
            plugins_by_id.insert(p.id.clone(), p);
        }
    }

    if let Some(managed_root) = managed_plugins_root {
        let managed = discover_managed_plugins(managed_root);
        primary_root = managed.codex_home;
        warnings.extend(managed.warnings);
        for mp in managed.marketplaces {
            marketplaces_by_name.insert(mp.name.clone(), mp);
        }
        for p in managed.plugins {
            plugins_by_id.insert(p.id.clone(), p);
        }
    }

    let mut plugins: Vec<DiscoveredCodexPlugin> = plugins_by_id.into_values().collect();
    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    let mut marketplaces: Vec<CodexMarketplaceConfig> = marketplaces_by_name.into_values().collect();
    marketplaces.sort_by(|a, b| a.name.cmp(&b.name));

    CodexPluginSnapshot {
        codex_home: primary_root,
        marketplaces,
        plugins,
        warnings,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketplaceSyncOutcome {
    pub marketplace_name: String,
    pub revision: Option<String>,
    pub installed_plugins: Vec<String>,
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if entry.file_name() == ".git" {
            continue;
        }
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn normalize_git_clone_urls(raw: &str, proxy: &ProxyConfig) -> Result<Vec<String>> {
    let trimmed = raw.trim();
    anyhow::ensure!(!trimmed.is_empty(), "Marketplace Git URL must not be empty");
    let raw_url = if trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("git@")
        || trimmed.starts_with("file://")
        || Path::new(trimmed).exists()
    {
        trimmed.to_string()
    } else if !trimmed.contains("://") && trimmed.split('/').count() == 2 {
        format!("https://github.com/{trimmed}.git")
    } else {
        bail!("Unsupported Git marketplace URL: {trimmed}");
    };
    Ok(proxy.github_url_candidates(&raw_url))
}

pub fn sync_git_marketplace(
    codex_home: &Path,
    mp: &CodexMarketplaceConfig,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    sync_git_marketplace_into_cache_dir(&codex_home.join("plugins").join("cache"), mp, proxy)
}

pub fn sync_git_marketplace_to_managed(
    managed_plugins_root: &Path,
    mp: &CodexMarketplaceConfig,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    let outcome = sync_git_marketplace_into_cache_dir(
        &managed_plugins_root.join("cache"),
        mp,
        proxy,
    )?;
    let mut state = load_managed_plugins_state(managed_plugins_root);
    let mut updated_mp = mp.clone();
    updated_mp.source_origin = CodexPluginSource::ManagedLocal;
    if let Some(ref rev) = outcome.revision {
        updated_mp.last_revision = Some(rev.clone());
    }
    if let Some(existing) = state
        .marketplaces
        .iter_mut()
        .find(|m| m.name == updated_mp.name)
    {
        *existing = updated_mp;
    } else {
        state.marketplaces.push(updated_mp);
    }
    for pid in &outcome.installed_plugins {
        state.enabled.entry(pid.clone()).or_insert(true);
    }
    save_managed_plugins_state(managed_plugins_root, &state)?;
    Ok(outcome)
}

fn sync_git_marketplace_into_cache_dir(
    cache_root: &Path,
    mp: &CodexMarketplaceConfig,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    if mp.source_type != CodexMarketplaceSourceType::Git {
        bail!("Marketplace '{}' is local and does not support Git sync", mp.name);
    }
    let clone_candidates = normalize_git_clone_urls(&mp.source, proxy)?;
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir().join(format!(
        "codex-mp-sync-{}-{seq}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));

    let mut clone_errors = Vec::new();
    let mut cloned = false;
    for clone_url in &clone_candidates {
        let _ = fs::remove_dir_all(&tmp_dir);
        let mut cmd = Command::new("git");
        cmd.arg("clone").arg("--depth").arg("1");
        if !mp.sparse_paths.is_empty() {
            cmd.arg("--filter=blob:none").arg("--sparse");
        }
        if let Some(git_ref) = mp.git_ref.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            cmd.arg("--branch").arg(git_ref);
        }
        cmd.arg(clone_url).arg(&tmp_dir);
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.env("GIT_HTTP_LOW_SPEED_LIMIT", "1000");
        cmd.env("GIT_HTTP_LOW_SPEED_TIME", "10");
        proxy.apply_to_command(&mut cmd);

        match cmd.output() {
            Ok(out) if out.status.success() => {
                cloned = true;
                break;
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                clone_errors.push(format!("{clone_url}: {stderr}"));
            }
            Err(err) => {
                clone_errors.push(format!("{clone_url}: {err}"));
            }
        }
    }

    if !cloned {
        let _ = fs::remove_dir_all(&tmp_dir);
        bail!("git clone failed: {}", clone_errors.join(" | "));
    }

    if !mp.sparse_paths.is_empty() {
        let mut sp_cmd = Command::new("git");
        sp_cmd
            .current_dir(&tmp_dir)
            .arg("sparse-checkout")
            .arg("set")
            .args(&mp.sparse_paths);
        proxy.apply_to_command(&mut sp_cmd);
        let _ = sp_cmd.output();
    }

    let rev_out = Command::new("git")
        .current_dir(&tmp_dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok();
    let revision = rev_out
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    let mut installed_plugins = Vec::new();
    let mut stack = vec![tmp_dir.clone()];
    while let Some(dir) = stack.pop() {
        if dir.join(".codex-plugin").join("plugin.json").is_file()
            || dir.join("plugin.json").is_file()
        {
            if let Some((mut manifest, _)) = parse_manifest(&dir) {
                if manifest.name.is_empty() {
                    manifest.name = dir
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("plugin")
                        .to_string();
                }
                let ver = if manifest.version.is_empty() {
                    "0.1.0".to_string()
                } else {
                    manifest.version.clone()
                };
                let dest_dir = cache_root
                    .join(&mp.name)
                    .join(&manifest.name)
                    .join(&ver);
                let stage_dir = cache_root
                    .join(&mp.name)
                    .join(&manifest.name)
                    .join(format!(".staging-{ver}"));
                let _ = fs::remove_dir_all(&stage_dir);
                copy_dir_recursive(&dir, &stage_dir)?;
                let _ = fs::remove_dir_all(&dest_dir);
                fs::rename(&stage_dir, &dest_dir)?;
                installed_plugins.push(format!("{}@{}", manifest.name, mp.name));
                continue;
            }
        }
        if let Ok(rd) = fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() && entry.file_name() != ".git" {
                    stack.push(p);
                }
            }
        }
    }

    let _ = fs::remove_dir_all(&tmp_dir);
    if installed_plugins.is_empty() {
        bail!("No Codex plugins (.codex-plugin/plugin.json) found in marketplace '{}'", mp.source);
    }
    installed_plugins.sort();
    Ok(MarketplaceSyncOutcome {
        marketplace_name: mp.name.clone(),
        revision,
        installed_plugins,
    })
}

fn build_git_marketplace_config(
    name_opt: Option<&str>,
    repo_url: &str,
    git_ref: Option<&str>,
    source_origin: CodexPluginSource,
) -> CodexMarketplaceConfig {
    let derived_name = name_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(slugify)
        .unwrap_or_else(|| {
            let tail = repo_url
                .trim()
                .trim_end_matches('/')
                .trim_end_matches(".git")
                .rsplit('/')
                .next()
                .unwrap_or("custom-marketplace");
            slugify(tail)
        });
    CodexMarketplaceConfig {
        name: derived_name,
        source_type: CodexMarketplaceSourceType::Git,
        source: repo_url.trim().to_string(),
        git_ref: git_ref.map(str::to_string),
        sparse_paths: Vec::new(),
        last_updated: None,
        last_revision: None,
        source_origin,
    }
}

pub fn install_marketplace_from_url(
    codex_home: &Path,
    name_opt: Option<&str>,
    repo_url: &str,
    git_ref: Option<&str>,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    let mp = build_git_marketplace_config(
        name_opt,
        repo_url,
        git_ref,
        CodexPluginSource::ExternalCodexHome,
    );
    sync_git_marketplace(codex_home, &mp, proxy)
}

pub fn install_marketplace_from_url_to_managed(
    managed_plugins_root: &Path,
    name_opt: Option<&str>,
    repo_url: &str,
    git_ref: Option<&str>,
    proxy: &ProxyConfig,
) -> Result<MarketplaceSyncOutcome> {
    let mp = build_git_marketplace_config(
        name_opt,
        repo_url,
        git_ref,
        CodexPluginSource::ManagedLocal,
    );
    sync_git_marketplace_to_managed(managed_plugins_root, &mp, proxy)
}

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
        candidates.push(dest_dir.join(rel));
    }
    for file in candidates {
        if !file.is_file() {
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
        let dest_dir = managed_plugins_root
            .join("cache")
            .join(&plugin.marketplace)
            .join(&plugin.name)
            .join(&plugin.version);
        let stage_dir = managed_plugins_root
            .join("cache")
            .join(&plugin.marketplace)
            .join(&plugin.name)
            .join(format!(".staging-migrate-{}", plugin.version));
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

#[cfg(test)]
mod tests {
    use super::*;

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

        let report =
            migrate_codex_plugins_to_managed(&codex_home, &managed_root, None).unwrap();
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
        assert!(p.agents_dir.as_ref().is_some_and(|d| d.starts_with(&managed_root)));
        assert_eq!(p.hooks.len(), 1);
        assert!(p.hooks[0].command.starts_with(&managed_root.to_string_lossy().to_string()));
        assert_eq!(p.mcp_servers.len(), 1);
        assert!(p.mcp_servers[0].args[0].starts_with(&managed_root.to_string_lossy().to_string()));
        assert!(!p.mcp_servers[0].args[1].contains("${CLAUDE_PLUGIN_ROOT}"));
        assert_eq!(
            p.mcp_servers[0].env.get("PLUGIN_DIR").map(String::as_str),
            Some(p.root_dir.to_string_lossy().as_ref())
        );
        assert_eq!(snap.marketplaces.len(), 1);
        assert_eq!(snap.marketplaces[0].source_origin, CodexPluginSource::ManagedLocal);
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
        assert_eq!(snap.marketplaces[0].source_origin, CodexPluginSource::ManagedLocal);
    }
}
